//! Chats an AI app keeps on this computer, and copying them from one profile to another.
//!
//! Claude is not here: its transcripts are shared by every profile and a copy needs new ids, which
//! the `multiplace` script does. The apps below keep everything in one folder per profile, so a
//! copy keeps its id and the two profiles never touch one file.
//!
//! Layouts read from the apps' own files on 2026-12-14, and the copies opened with their engines:
//!  * Codex (ChatGPT.app 26.1204): `<home>/sessions/**/rollout-…<id>….jsonl[.zst]`, the same in
//!    `archived_sessions`. Its databases are built from those files when it starts; only a title
//!    given later has to be set again, through the app's own `codex app-server`.
//!  * Antigravity 2.40: `conversations/<id>.db` (older: `.pb`), `brain/<id>/`,
//!    `annotations/<id>.pbtxt`, and an index, `agyhub_summaries_proto.pb`, without which a chat is
//!    not listed. `conversation_summaries.db` is rebuilt from that index.
//!  * Grok Build 3.35.4: `sessions/<id>/` (`meta.json`, `session.sqlite`) in its helper's folder, and
//!    the plain transcript in `projects/<folder>/agent-transcripts/<id>/`. Its lists are built from
//!    those when it starts (seen 2026-12-19: a copied session is listed within seconds).
//!  * DeepSeek Harness 0.3.0: `sessions/<folder>/<id>/`, a summary in `storages/session_projcache`,
//!    and the list itself in `storages/workspace.json`, without which a session is not shown.
//!  * Hermes 1.0.6: one database for all. Its own export and import do the work, through its own
//!    Python (`hermes_sessions.py`).
//!  * OpenCode 2.6.4: one database in the profile's home. The export and import of the program that
//!    comes inside the app do the work (2026-12-20: the copy went on with its conversation).
//!
//! The source is only ever read. The destination app must be closed: it rewrites its index on exit.
use crate::{launch, paths, proc, Error};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Store {
    Codex,
    Antigravity,
    Grok,
    Dsh,
    Hermes,
    OpenCode,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Chat {
    pub id: String,
    pub title: String,
    /// Seconds since 1970, 0 when unknown.
    pub updated: i64,
    pub folder: String,
    pub archived: bool,
}

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct Copied {
    pub copied: usize,
    /// Already in the destination; left exactly as they were there.
    pub skipped: usize,
    /// Some titles could not be set; those chats show their first message instead.
    pub untitled: bool,
}

fn store_of(app: &str) -> Option<Store> {
    match app.to_lowercase().as_str() {
        "chatgpt" | "codex" => Some(Store::Codex),
        "antigravity" => Some(Store::Antigravity),
        "grok build" | "cursor" => Some(Store::Grok),
        "deepseek harness" => Some(Store::Dsh),
        "hermes" => Some(Store::Hermes),
        "opencode" => Some(Store::OpenCode),
        _ => None,
    }
}

/// Can this app's chats be copied between its profiles?
pub fn supported(app: &str) -> bool {
    store_of(app).is_some()
}

/// Where a profile keeps its chats. "main" is the app as installed, outside MultiPlace.
fn place(store: Store, app: &str, profile: &str) -> Result<PathBuf, Error> {
    if profile == "main" {
        if store == Store::Hermes {
            // beside its checkout: `~/.hermes`, on Windows `%LOCALAPPDATA%\hermes`
            return Ok(hermes_code()?.parent().ok_or(Error::NoHome)?.to_path_buf());
        }
        let home = directories::BaseDirs::new().ok_or(Error::NoHome)?.home_dir().to_path_buf();
        return Ok(home.join(match store {
            Store::Codex => ".codex",
            Store::Antigravity => ".gemini",
            Store::Grok => ".grok/agent-host-daemon",
            Store::Dsh => ".dsh",
            Store::Hermes => unreachable!("answered above"),
            Store::OpenCode => "", // the home folder itself
        }));
    }
    paths::validate_name(profile)?;
    let data = paths::profile_data_dir(app, profile)?;
    if !data.is_dir() {
        return Err(Error::NoProfile(format!("{app}/{profile}")));
    }
    Ok(match store {
        Store::Codex => data.join(launch::CODEX_HOME_DIR),
        Store::Antigravity => data.parent().ok_or(Error::NoHome)?.join("home/.gemini"),
        Store::Grok => data.join(launch::GROK_HOME_DIR),
        Store::Dsh => data.join(launch::DSH_HOME_DIR),
        Store::Hermes => data.join(launch::HERMES_HOME_DIR),
        Store::OpenCode => data.parent().ok_or(Error::NoHome)?.join("home"),
    })
}

pub fn list(app: &str, profile: &str) -> Result<Vec<Chat>, Error> {
    let store = store_of(app).ok_or_else(|| Error::AppNotFound(app.into()))?;
    let at = place(store, app, profile)?;
    let mut v = match store {
        Store::Codex => codex_list(&at)?,
        Store::Antigravity => ag_list(&at)?,
        Store::Grok => grok_list(&at)?,
        Store::Dsh => dsh_list(&at)?,
        Store::Hermes => hermes_list(&at)?,
        Store::OpenCode => oc_list(&at)?,
    };
    v.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
    Ok(v)
}

pub fn copy(app: &str, from: &str, to: &str, ids: &[String]) -> Result<Copied, Error> {
    let store = store_of(app).ok_or_else(|| Error::AppNotFound(app.into()))?;
    let (src, dst) = (place(store, app, from)?, place(store, app, to)?);
    if from == to {
        return Err(Error::Exists(format!("{app}/{to}")));
    }
    let bundle = launch::resolve_app(app).ok();
    if to == "main" {
        if bundle.as_deref().is_some_and(proc::main_app_running) {
            return Err(Error::Running(app.into()));
        }
    } else {
        let s = proc::settle(&paths::profile_data_dir(app, to)?);
        if s.is_running() {
            return Err(Error::Running(to.into()));
        }
        if !s.is_certain() {
            return Err(Error::Uncertain(to.into(), s.opaque, s.opaque_names.join(", ")));
        }
    }
    private_dir(&dst)?;
    // A linked folder would make the "copy" write into the very chats it came from.
    if src.canonicalize()? == dst.canonicalize()? {
        return Err(Error::OutsideRoot(dst.display().to_string()));
    }
    match store {
        Store::Codex => {
            let (mut done, names) = codex_copy(&src, &dst, ids)?;
            if !names.is_empty() {
                let engine = bundle.map(|b| b.join("Contents/Resources/codex-cli/bin/codex"));
                done.untitled = !engine.is_some_and(|e| codex_names(&e, &dst, &names).is_ok());
            }
            Ok(done)
        }
        Store::Antigravity => ag_copy(&src, &dst, ids),
        Store::Grok => grok_copy(&src, &dst, ids),
        Store::Dsh => dsh_copy(&src, &dst, ids),
        Store::Hermes => hermes_copy(&src, &dst, ids),
        Store::OpenCode => oc_copy(&oc_engine(&bundle.ok_or_else(|| Error::AppNotFound(app.into()))?)?, &src, &dst, ids),
    }
}

/* ------------------------------------------------------------------ shared pieces */

fn private_dir(p: &Path) -> Result<(), Error> {
    if !p.exists() {
        std::fs::create_dir_all(p)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// A name nothing lists, on the same disk, so the last step is a rename and never half a file.
fn part(to: &Path) -> PathBuf {
    let mut n = to.file_name().unwrap_or_default().to_os_string();
    n.push(".multiplace-part");
    to.with_file_name(n)
}

/// Copy one file, keeping its time (Codex orders chats by it). Never replaces an existing one.
fn copy_file(from: &Path, to: &Path) -> Result<(), Error> {
    if to.exists() {
        return Ok(());
    }
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = part(to);
    std::fs::copy(from, &tmp)?;
    if let Ok(t) = std::fs::metadata(from).and_then(|m| m.modified()) {
        let _ = std::fs::File::options().write(true).open(&tmp).and_then(|f| f.set_modified(t));
    }
    std::fs::rename(&tmp, to)?;
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (t, dest) = (e.file_type()?, to.join(e.file_name()));
        if t.is_dir() {
            copy_tree(&e.path(), &dest)?;
        } else if t.is_file() {
            copy_file(&e.path(), &dest)?;
        } // links are left behind: they may lead anywhere
    }
    Ok(())
}

fn pending(db: &Path) -> bool {
    let mut w = db.as_os_str().to_os_string();
    w.push("-wal");
    std::fs::metadata(w).is_ok_and(|m| m.len() > 0)
}

/// Read-only, and patient: the source app may be open and writing. Even a read-only SQLite leaves
/// two helper files beside a database, so one nobody is writing to is opened as `immutable`.
fn open_ro(p: &Path) -> Result<Connection, Error> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if !pending(p) {
        let mut uri = String::from("file:");
        if !p.has_root() || !p.to_string_lossy().starts_with('/') {
            uri.push_str("///"); // Windows: file:///C:/…
        }
        for b in p.to_string_lossy().replace('\\', "/").bytes() {
            match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' | b':' => uri.push(b as char),
                _ => uri.push_str(&format!("%{b:02X}")),
            }
        }
        uri.push_str("?immutable=1");
        return Ok(Connection::open_with_flags(uri, flags | OpenFlags::SQLITE_OPEN_URI)?);
    }
    let c = Connection::open_with_flags(p, flags)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(c)
}

/// Copy one database as a whole, also while the source app is writing to it.
fn copy_db(db: &Path, new: &Path) -> Result<(), Error> {
    let tmp = part(new);
    let _ = std::fs::remove_file(&tmp); // ours, from a copy that was cut short
    let quiet = !pending(db);
    open_ro(db)?.execute("vacuum into ?1", [tmp.to_string_lossy()])?;
    if quiet && pending(db) {
        // the app began writing while we read: take it again, the careful way
        std::fs::remove_file(&tmp)?;
        open_ro(db)?.execute("vacuum into ?1", [tmp.to_string_lossy()])?;
    }
    std::fs::rename(&tmp, new)?;
    Ok(())
}

/// One line, short enough for a row.
fn line(s: &str) -> String {
    let l = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    l.chars().take(140).collect()
}

/* ------------------------------------------------------------------ Codex */

const CODEX_FOLDERS: [&str; 2] = ["sessions", "archived_sessions"];

fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
        })
}

/// `rollout-2026-11-02T22-08-44-<thread>[_<segment>].jsonl[.zst]` → the thread.
fn thread_of(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("rollout-")?.get(20..)?;
    name.contains(".jsonl").then_some(())?;
    rest.get(..36).filter(|id| is_uuid(id))
}

/// Every transcript file by thread, as paths relative to the Codex folder.
fn rollouts(home: &Path) -> BTreeMap<String, Vec<PathBuf>> {
    fn walk(dir: &Path, rel: &Path, out: &mut BTreeMap<String, Vec<PathBuf>>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let (Ok(t), name) = (e.file_type(), e.file_name()) else { continue };
            if t.is_dir() {
                walk(&e.path(), &rel.join(&name), out);
            } else if let Some(id) = name.to_str().filter(|n| !n.ends_with("-part")).and_then(thread_of) {
                out.entry(id.to_string()).or_default().push(rel.join(&name));
            }
        }
    }
    let mut out = BTreeMap::new();
    for f in CODEX_FOLDERS {
        walk(&home.join(f), Path::new(f), &mut out);
    }
    out
}

/// The app numbers this file when it changes its layout; the newest one is in use.
fn codex_db(home: &Path) -> Option<PathBuf> {
    std::fs::read_dir(home)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_str()?.strip_prefix("state_")?.strip_suffix(".sqlite")?.parse::<u32>().ok()?;
            Some((n, e.path()))
        })
        .max()
        .map(|(_, p)| p)
}

fn codex_list(home: &Path) -> Result<Vec<Chat>, Error> {
    let mut files = rollouts(home);
    let mut out = Vec::new();
    if let Some(db) = codex_db(home) {
        let c = open_ro(&db)?;
        let mut q = c.prepare(
            "select id, coalesce(nullif(name,''), nullif(preview,''), title, ''), updated_at, cwd, archived,
                    coalesce(thread_source,'')='subagent' or source like '{\"subagent%' or source in ('exec','mcp') or preview=''
             from threads",
        )?;
        let rows = q.query_map([], |r| {
            Ok((
                Chat {
                    id: r.get(0)?,
                    title: line(&r.get::<_, String>(1)?),
                    updated: r.get(2)?,
                    folder: r.get(3)?,
                    archived: r.get::<_, i64>(4)? != 0,
                },
                r.get::<_, i64>(5)? != 0,
            ))
        })?;
        for row in rows {
            let (chat, hidden) = row?;
            // no file: the chat itself is gone, whatever the database still says
            if files.remove(&chat.id).is_some() && !hidden {
                out.push(chat);
            }
        }
    }
    // Copied in but not opened yet: the app has not read these files into its database.
    for (id, f) in files {
        let updated = f.iter().filter_map(|p| modified(&home.join(p))).max().unwrap_or(0);
        out.push(Chat { id, title: String::new(), updated, folder: String::new(), archived: f[0].starts_with("archived_sessions") });
    }
    Ok(out)
}

fn modified(p: &Path) -> Option<i64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}

/// Copies the transcripts; returns the titles that still have to be set. Not for archived chats:
/// the engine refuses to rename those, and they show their first message.
fn codex_copy(src: &Path, dst: &Path, ids: &[String]) -> Result<(Copied, Vec<(String, String)>), Error> {
    let (have, theirs) = (rollouts(src), rollouts(dst));
    let titles: BTreeMap<String, String> = codex_db(src)
        .and_then(|db| {
            let c = open_ro(&db).ok()?;
            let mut q = c.prepare("select id, name from threads where coalesce(name,'')<>'' and archived=0").ok()?;
            let m = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).ok()?.flatten().collect();
            Some(m)
        })
        .unwrap_or_default();
    let (mut done, mut names) = (Copied::default(), Vec::new());
    for id in ids {
        if theirs.contains_key(id) {
            done.skipped += 1;
            continue;
        }
        let Some(files) = have.get(id) else { return Err(Error::NoProfile(id.clone())) };
        for f in files {
            copy_file(&src.join(f), &dst.join(f))?;
        }
        done.copied += 1;
        if let Some(n) = titles.get(id) {
            names.push((id.clone(), n.clone()));
        }
    }
    Ok((done, names))
}

/// Ask the app's own engine to read the new files and give them their titles back.
fn codex_names(engine: &Path, home: &Path, names: &[(String, String)]) -> Result<(), Error> {
    let fail = |m: &str| Error::LaunchFailed(m.into());
    let mut child = std::process::Command::new(engine)
        .arg("app-server")
        .env("CODEX_HOME", home)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let (tx, rx) = std::sync::mpsc::channel::<serde_json::Value>();
    let out = child.stdout.take().ok_or_else(|| fail("no output"))?;
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str(&l) {
                if tx.send(v).is_err() {
                    break;
                }
            }
        }
    });
    let mut talk = || -> Result<(), Error> {
        let mut input = child.stdin.take().ok_or_else(|| fail("no input"))?;
        let mut ask = |id: u64, method: &str, params: serde_json::Value| -> Result<(), Error> {
            writeln!(input, "{}", serde_json::json!({"id": id, "method": method, "params": params}))?;
            loop {
                let v = rx.recv_timeout(std::time::Duration::from_secs(20)).map_err(|_| fail("no answer"))?;
                if v["id"] == id {
                    return if v.get("error").is_some() { Err(fail(&v["error"].to_string())) } else { Ok(()) };
                }
            }
        };
        ask(1, "initialize", serde_json::json!({"clientInfo": {"name": "multiplace", "version": crate::VERSION}}))?;
        for archived in [false, true] {
            ask(2, "thread/list", serde_json::json!({"limit": 50, "archived": archived}))?;
        }
        let mut all = Ok(());
        for (i, (id, name)) in names.iter().enumerate() {
            let one = ask(3 + i as u64, "thread/name/set", serde_json::json!({"threadId": id, "name": name}));
            if one.is_err() {
                all = one;
            }
        }
        all
    };
    let r = talk();
    let _ = child.kill();
    let _ = child.wait();
    r
}

/* ------------------------------------------------------------------ Antigravity */

const AG_INDEX: &str = "agyhub_summaries_proto.pb";

fn varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let (mut v, mut shift) = (0u64, 0);
    loop {
        let c = *b.get(*at)?;
        *at += 1;
        v |= u64::from(c & 127).checked_shl(shift)?;
        if c < 128 {
            return Some(v);
        }
        shift += 7;
    }
}

fn put(out: &mut Vec<u8>, field: u64, body: &[u8]) {
    for mut v in [field << 3 | 2, body.len() as u64] {
        while v > 127 {
            out.push(v as u8 | 128);
            v >>= 7;
        }
        out.push(v as u8);
    }
    out.extend_from_slice(body);
}

/// The text/message fields and the number fields of one protobuf message. `None`: not protobuf.
#[allow(clippy::type_complexity)]
fn fields(b: &[u8]) -> Option<(Vec<(u64, &[u8])>, Vec<(u64, u64)>)> {
    let (mut i, mut texts, mut nums) = (0, Vec::new(), Vec::new());
    while i < b.len() {
        let tag = varint(b, &mut i)?;
        match tag & 7 {
            0 => nums.push((tag >> 3, varint(b, &mut i)?)),
            2 => {
                let n = usize::try_from(varint(b, &mut i)?).ok()?;
                let end = i.checked_add(n)?;
                texts.push((tag >> 3, b.get(i..end)?));
                i = end;
            }
            1 => i += 8,
            5 => i += 4,
            _ => return None,
        }
    }
    Some((texts, nums))
}

/// id → summary. A file we cannot read is an error, never "empty": appending to it would be a guess.
fn ag_index(at: &Path) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    let p = at.join(AG_INDEX);
    if !p.exists() {
        return Ok(BTreeMap::new());
    }
    let b = std::fs::read(&p)?;
    let bad = || Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, AG_INDEX));
    let mut out = BTreeMap::new();
    for (f, body) in fields(&b).ok_or_else(bad)?.0 {
        if f != 1 {
            continue;
        }
        let t = fields(body).ok_or_else(bad)?.0;
        let get = |n| t.iter().find(|x| x.0 == n).map(|x| x.1.to_vec());
        if let (Some(id), Some(s)) = (get(1).and_then(|v| String::from_utf8(v).ok()), get(2)) {
            out.insert(id, s);
        }
    }
    Ok(out)
}

struct AgRow {
    chat: Chat,
    parent: String,
    project: String,
    summary: Vec<u8>,
}

fn ag_rows(at: &Path) -> Result<BTreeMap<String, AgRow>, Error> {
    let mut out = BTreeMap::new();
    let on_disk = |id: &str| is_uuid(id) && ["db", "pb"].iter().any(|x| at.join(format!("conversations/{id}.{x}")).is_file());
    let db = at.join("conversation_summaries.db");
    if db.is_file() {
        let c = open_ro(&db)?;
        let mut q = c.prepare(
            "select conversation_id, coalesce(nullif(title,''), preview), coalesce(cast(strftime('%s', substr(last_modified_time,1,19)) as integer),0),
                    workspace_uris, parent_conversation_id, project_id, raw_summary
             from conversation_summaries where app_data_dir in ('antigravity','')",
        )?;
        let rows = q.query_map([], |r| {
            let uris: String = r.get(3)?;
            let first = serde_json::from_str::<Vec<String>>(&uris).ok().and_then(|v| v.into_iter().next());
            Ok(AgRow {
                chat: Chat {
                    id: r.get(0)?,
                    title: line(&r.get::<_, String>(1)?),
                    updated: r.get(2)?,
                    folder: first.map(|u| from_uri(&u)).unwrap_or_default(),
                    archived: false,
                },
                parent: r.get(4)?,
                project: r.get(5)?,
                summary: r.get::<_, Option<Vec<u8>>>(6)?.unwrap_or_default(),
            })
        })?;
        for r in rows {
            let r = r?;
            if on_disk(&r.chat.id) {
                out.insert(r.chat.id.clone(), r);
            }
        }
    }
    // Copied in but not opened yet, or newer than the table.
    let index = ag_index(at)?;
    let ids: Vec<String> = index.keys().cloned().collect();
    for (id, summary) in index {
        if out.get(&id).is_some_and(|r| !r.summary.is_empty()) || !on_disk(&id) {
            continue;
        }
        let Some((t, _)) = fields(&summary) else { continue };
        let text = |n| t.iter().find(|x| x.0 == n).map(|x| x.1).unwrap_or_default();
        let updated = fields(text(3)).and_then(|f| f.1.first().map(|x| x.1 as i64)).unwrap_or(0);
        let title = line(&String::from_utf8_lossy(text(1)));
        let folder = fields(text(9)).and_then(|f| f.0.first().map(|x| from_uri(&String::from_utf8_lossy(x.1)))).unwrap_or_default();
        // a helper's summary names the chat that started it
        let about = text(17);
        let parent = ids.iter().find(|o| **o != id && about.windows(36).any(|w| w == o.as_bytes())).cloned().unwrap_or_default();
        let chat = Chat { id: id.clone(), title, updated, folder, archived: false };
        out.insert(id, AgRow { chat, parent, project: String::new(), summary });
    }
    Ok(out)
}

/// `file:///a%20b` → `/a b`
fn from_uri(u: &str) -> String {
    let b = u.strip_prefix("file://").unwrap_or(u).as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn ag_list(gemini: &Path) -> Result<Vec<Chat>, Error> {
    // A helper's chat belongs to the chat that started it, and goes along with that one.
    Ok(ag_rows(&gemini.join("antigravity"))?
        .into_values()
        .filter(|r| r.parent.is_empty() && !r.chat.title.is_empty())
        .map(|r| r.chat)
        .collect())
}

fn ag_copy(src: &Path, dst: &Path, ids: &[String]) -> Result<Copied, Error> {
    let (from, to) = (src.join("antigravity"), dst.join("antigravity"));
    let rows = ag_rows(&from)?;
    let mut index = ag_index(&to)?;
    private_dir(&to)?;
    let there = |id: &str| ["db", "pb"].iter().any(|x| to.join(format!("conversations/{id}.{x}")).exists());
    let mut done = Copied::default();
    for id in ids {
        if !rows.contains_key(id) {
            return Err(Error::NoProfile(id.clone()));
        }
        if there(id) && index.contains_key(id) {
            done.skipped += 1;
            continue;
        }
        // the chat and every helper below it
        let mut group = BTreeSet::from([id.clone()]);
        loop {
            let more: Vec<_> = rows.values().filter(|r| group.contains(&r.parent) && !group.contains(&r.chat.id)).map(|r| r.chat.id.clone()).collect();
            if more.is_empty() {
                break;
            }
            group.extend(more);
        }
        let mut entries = Vec::new();
        for g in &group {
            let row = &rows[g];
            let db = from.join(format!("conversations/{g}.db"));
            let new = to.join(format!("conversations/{g}.db"));
            std::fs::create_dir_all(to.join("conversations"))?;
            if db.is_file() && !new.exists() {
                copy_db(&db, &new)?;
            }
            for f in [format!("conversations/{g}.pb"), format!("annotations/{g}.pbtxt")] {
                if from.join(&f).is_file() {
                    copy_file(&from.join(&f), &to.join(&f))?;
                }
            }
            if from.join("brain").join(g).is_dir() {
                copy_tree(&from.join("brain").join(g), &to.join("brain").join(g))?;
            }
            ag_project(src, dst, &row.project)?;
            if !index.contains_key(g) && !row.summary.is_empty() {
                let mut e = Vec::new();
                put(&mut e, 1, g.as_bytes());
                put(&mut e, 2, &row.summary);
                put(&mut entries, 1, &e);
                index.insert(g.clone(), row.summary.clone());
            }
        }
        // Last, so a chat is never listed before its files are there. Entries simply follow each other.
        let p = to.join(AG_INDEX);
        let mut all = if p.exists() { std::fs::read(&p)? } else { Vec::new() };
        all.extend(entries);
        std::fs::write(part(&p), all)?;
        std::fs::rename(part(&p), &p)?;
        done.copied += 1;
    }
    Ok(done)
}

/// A chat names the project it belongs to. Its folders go along; what the user allowed the agent to
/// do there does not — the other profile asks again.
fn ag_project(src: &Path, dst: &Path, id: &str) -> Result<(), Error> {
    if !is_uuid(id) {
        return Ok(());
    }
    let rel = format!("config/projects/{id}.json");
    let (from, to) = (src.join(&rel), dst.join(&rel));
    if to.exists() || !from.is_file() {
        return Ok(());
    }
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&std::fs::read(&from)?) else { return Ok(()) };
    if let Some(g) = v.pointer_mut("/permissionGrants/permissionGrants") {
        *g = serde_json::json!({});
    }
    std::fs::create_dir_all(dst.join("config/projects"))?;
    std::fs::write(&to, serde_json::to_vec_pretty(&v).map_err(std::io::Error::from)?)?;
    Ok(())
}

/* ------------------------------------------------------------------ Grok Build */

fn grok_list(root: &Path) -> Result<Vec<Chat>, Error> {
    let Ok(rd) = std::fs::read_dir(root.join("sessions")) else { return Ok(Vec::new()) };
    Ok(rd
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str().filter(|n| is_uuid(n))?.to_string();
            let m: serde_json::Value = serde_json::from_slice(&std::fs::read(e.path().join("meta.json")).ok()?).ok()?;
            e.path().join("session.sqlite").is_file().then(|| Chat {
                id,
                title: line(m["title"].as_str().unwrap_or("")),
                updated: m["updatedAtMs"].as_i64().unwrap_or(0) / 1000,
                folder: m["workspacePaths"][0].as_str().unwrap_or("").to_string(),
                archived: m["isArchived"].as_bool().unwrap_or(false),
            })
        })
        .collect())
}

fn grok_copy(src: &Path, dst: &Path, ids: &[String]) -> Result<Copied, Error> {
    let mut done = Copied::default();
    for id in ids {
        let (from, to) = (src.join("sessions").join(id), dst.join("sessions").join(id));
        if !is_uuid(id) || !from.join("session.sqlite").is_file() {
            return Err(Error::NoProfile(id.clone()));
        }
        if to.exists() {
            done.skipped += 1;
            continue;
        }
        private_dir(&dst.join("sessions"))?;
        // put together under a name that is no session's, so half a session is never listed
        let tmp = part(&to);
        let _ = std::fs::remove_dir_all(&tmp); // ours, from a copy that was cut short
        private_dir(&tmp)?;
        for e in std::fs::read_dir(&from)?.flatten() {
            let (t, name) = (e.file_type()?, e.file_name());
            if t.is_dir() {
                copy_tree(&e.path(), &tmp.join(&name))?;
            } else if t.is_file() && !name.to_string_lossy().starts_with("session.sqlite") {
                copy_file(&e.path(), &tmp.join(&name))?;
            }
        }
        copy_db(&from.join("session.sqlite"), &tmp.join("session.sqlite"))?;
        for p in std::fs::read_dir(src.join("projects")).into_iter().flatten().flatten() {
            let rel = Path::new("projects").join(p.file_name()).join("agent-transcripts").join(id);
            if src.join(&rel).is_dir() {
                copy_tree(&src.join(&rel), &dst.join(&rel))?;
            }
        }
        std::fs::rename(&tmp, &to)?;
        done.copied += 1;
    }
    Ok(done)
}

/* ------------------------------------------------------------------ DeepSeek Harness */

const DSH_LIST: &str = "storages/workspace.json";

fn dsh_id(s: &str) -> bool {
    s.strip_prefix("session-").is_some_and(is_uuid)
}

fn read_json(p: &Path) -> Result<serde_json::Value, Error> {
    Ok(serde_json::from_slice(&std::fs::read(p)?).map_err(std::io::Error::from)?)
}

/// The folder of one session, relative to the app's own.
fn dsh_at(home: &Path, id: &str) -> Option<PathBuf> {
    std::fs::read_dir(home.join("sessions")).ok()?.flatten().find_map(|e| {
        let rel = Path::new("sessions").join(e.file_name()).join(id);
        home.join(&rel).is_dir().then_some(rel)
    })
}

fn dsh_cache(id: &str) -> String {
    format!("storages/session_projcache/sessions/{id}.json")
}

fn dsh_list(home: &Path) -> Result<Vec<Chat>, Error> {
    if !home.join(DSH_LIST).is_file() {
        return Ok(Vec::new());
    }
    let all = read_json(&home.join(DSH_LIST))?;
    let archived = all["global"]["archivedSessionIds"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for w in all["tables"]["workspaces"].as_object().into_iter().flat_map(|m| m.values()) {
        for id in w["sessionIds"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).filter(|i| dsh_id(i)) {
            let Some(at) = dsh_at(home, id) else { continue };
            let sum = read_json(&home.join(dsh_cache(id))).unwrap_or_default();
            let row = |n: &str| sum["record"]["rows"][n]["val"].clone();
            if row("sessionListMetadata")["blank"] == true {
                continue; // the empty "New Session" every window keeps ready
            }
            let (title, first) = (row("title"), row("titleInput"));
            let at_ms = row("sessionListMetadata")["lastPromptAt"].as_i64();
            out.push(Chat {
                id: id.into(),
                title: line(title.as_str().or(first["first"]["text"].as_str()).unwrap_or("")),
                updated: at_ms.map(|m| m / 1000).or_else(|| modified(&home.join(at))).unwrap_or(0),
                folder: w["path"].as_str().unwrap_or("").into(),
                archived: archived.iter().any(|a| a == id),
            });
        }
    }
    Ok(out)
}

fn dsh_copy(src: &Path, dst: &Path, ids: &[String]) -> Result<Copied, Error> {
    let from = read_json(&src.join(DSH_LIST))?;
    let list = dst.join(DSH_LIST);
    let mut to = if list.is_file() {
        read_json(&list)?
    } else {
        // never opened: an empty list of the same kind, which the app then adds its own folder to
        let mut e = from.clone();
        e["global"] = serde_json::json!({"initialized": false, "workspaceIds": [], "archivedSessionIds": [], "pinnedSessionIds": []});
        e["tables"] = serde_json::json!({"workspaces": {}});
        e
    };
    let bad = || Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, DSH_LIST));
    if from["unit"] != to["unit"] {
        return Err(bad()); // written by another version of the app: adding to it would be a guess
    }
    let mut done = Copied::default();
    for id in ids {
        let home = from["tables"]["workspaces"].as_object().and_then(|m| {
            m.iter().find(|(_, w)| w["sessionIds"].as_array().is_some_and(|s| s.iter().any(|i| i == id)))
        });
        let (Some((key, ws)), Some(rel), true) = (home, dsh_at(src, id), dsh_id(id)) else {
            return Err(Error::NoProfile(id.clone()));
        };
        let spaces = to["tables"]["workspaces"].as_object_mut().ok_or_else(bad)?;
        let listed = spaces.values().any(|w| w["sessionIds"].as_array().is_some_and(|s| s.iter().any(|i| i == id)));
        if listed && dsh_at(dst, id).is_some() {
            done.skipped += 1;
            continue;
        }
        for e in std::fs::read_dir(src.join(&rel))?.flatten() {
            let (t, new) = (e.file_type()?, dst.join(&rel).join(e.file_name()));
            if t.is_dir() {
                copy_tree(&e.path(), &new)?;
            } else if t.is_file() && e.file_name() != "session.lock" {
                copy_file(&e.path(), &new)?;
            }
        }
        if src.join(dsh_cache(id)).is_file() {
            copy_file(&src.join(dsh_cache(id)), &dst.join(dsh_cache(id)))?;
        }
        if !listed {
            let same = spaces.iter().find(|(_, w)| w["path"] == ws["path"]).map(|(k, _)| k.clone());
            let k = same.unwrap_or_else(|| key.clone());
            let w = spaces.entry(k.clone()).or_insert_with(|| {
                let mut w = ws.clone();
                w["sessionIds"] = serde_json::json!([]);
                w
            });
            w["sessionIds"].as_array_mut().ok_or_else(bad)?.insert(0, id.as_str().into());
            let order = to["global"]["workspaceIds"].as_array_mut().ok_or_else(bad)?;
            if !order.iter().any(|o| *o == k) {
                order.push(k.into());
            }
        }
        // Last, so a session is never listed before its files are there.
        std::fs::create_dir_all(dst.join("storages"))?;
        std::fs::write(part(&list), serde_json::to_vec_pretty(&to).map_err(std::io::Error::from)?)?;
        std::fs::rename(part(&list), &list)?;
        done.copied += 1;
    }
    Ok(done)
}

/* ------------------------------------------------------------------ Hermes */

fn hermes_code() -> Result<PathBuf, Error> {
    crate::adapter::hermes_root().ok_or_else(|| Error::AppNotFound("Hermes".into()))
}

/// Ask Hermes's own code; see `hermes_sessions.py`. `home` is the profile it runs as.
fn hermes_ask(home: &Path, args: &[&std::ffi::OsStr]) -> Result<serde_json::Value, Error> {
    let code = hermes_code()?;
    let python = code.join(if cfg!(windows) { "venv/Scripts/python.exe" } else { "venv/bin/python" });
    let mut cmd = std::process::Command::new(python);
    cmd.arg("-c").arg(include_str!("hermes_sessions.py")).args(args);
    cmd.current_dir(&code).env("HERMES_HOME", home).env("PYTHONPATH", &code).env("PYTHONDONTWRITEBYTECODE", "1").env("PYTHONUTF8", "1");
    cmd.stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let out = cmd.output()?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr);
        return Err(Error::LaunchFailed(format!("Hermes: {}", e.lines().last().unwrap_or("no answer"))));
    }
    Ok(serde_json::from_slice(&out.stdout).map_err(std::io::Error::from)?)
}

fn hermes_list(home: &Path) -> Result<Vec<Chat>, Error> {
    if !home.join("state.db").is_file() {
        return Ok(Vec::new());
    }
    let v = hermes_ask(home, &["list".as_ref(), home.as_os_str()])?;
    let text = |c: &serde_json::Value, n: &str| c[n].as_str().unwrap_or("").to_string();
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .map(|c| Chat {
            id: text(c, "id"),
            title: line(&text(c, "title")),
            updated: c["updated"].as_i64().unwrap_or(0),
            folder: text(c, "folder"),
            archived: c["archived"] == true,
        })
        .collect())
}

fn hermes_copy(src: &Path, dst: &Path, ids: &[String]) -> Result<Copied, Error> {
    let mut args = vec!["copy".as_ref(), src.as_os_str(), dst.as_os_str()];
    args.extend(ids.iter().map(std::ffi::OsStr::new));
    let v = hermes_ask(dst, &args)?;
    let n = |k: &str| v[k].as_u64().unwrap_or(0) as usize;
    Ok(Copied { copied: n("copied"), skipped: n("skipped"), untitled: false })
}

/* ------------------------------------------------------------------ OpenCode */

const OC_DB: &str = ".local/share/opencode/opencode.db";

/// The command-line program inside the app.
fn oc_engine(app: &Path) -> Result<PathBuf, Error> {
    let name = if cfg!(windows) { "opencode-cli.exe" } else { "opencode-cli" };
    let beside = app.canonicalize()?.parent().ok_or(Error::NoHome)?.to_path_buf();
    [app.join("Contents/Resources"), beside.clone(), beside.join("resources"), beside.join("../lib/OpenCode"), beside.join("../lib/opencode")]
        .iter()
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .ok_or_else(|| Error::LaunchFailed(format!("{name} is not in the app")))
}

fn oc_list(home: &Path) -> Result<Vec<Chat>, Error> {
    let db = home.join(OC_DB);
    if !db.is_file() {
        return Ok(Vec::new());
    }
    let c = open_ro(&db)?;
    // a session with a parent belongs to an agent that worked inside another one
    let mut q = c.prepare("select id, coalesce(title,''), time_updated/1000, directory, time_archived is not null from session_v2 where parent_id is null")?;
    let rows = q.query_map([], |r| {
        Ok(Chat { id: r.get(0)?, title: line(&r.get::<_, String>(1)?), updated: r.get(2)?, folder: r.get(3)?, archived: r.get(4)? })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Run OpenCode's own program with `home` as its home, on a server of its own that ends with it.
fn oc_run(engine: &Path, home: &Path, args: &[&std::ffi::OsStr], out: std::process::Stdio) -> Result<(), Error> {
    let mut cmd = std::process::Command::new(engine);
    cmd.args(args).current_dir(home).env("HOME", home).env("CFFIXED_USER_HOME", home).env("USERPROFILE", home);
    for v in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"] {
        cmd.env_remove(v);
    }
    cmd.stdin(std::process::Stdio::null()).stdout(out).stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let done = cmd.spawn()?.wait_with_output()?;
    if !done.status.success() {
        let e = String::from_utf8_lossy(&done.stderr);
        return Err(Error::LaunchFailed(format!("OpenCode: {}", e.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no answer"))));
    }
    Ok(())
}

/// The program writes to the home it runs in, so it is given a copy of the source's database.
fn oc_copy(engine: &Path, src: &Path, dst: &Path, ids: &[String]) -> Result<Copied, Error> {
    let mut done = Copied::default();
    let have: BTreeSet<String> = oc_ids(dst)?.into_iter().map(|(id, ..)| id).collect();
    let all = oc_ids(src)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = std::env::temp_dir().join(format!("multiplace-opencode-{}-{now}", std::process::id()));
    private_dir(&tmp)?;
    let r = (|| {
        for id in ids {
            let Some(chat) = all.iter().find(|(i, ..)| i == id) else { continue };
            if have.contains(id) {
                done.skipped += 1;
                continue;
            }
            let db = tmp.join(OC_DB);
            if !db.exists() {
                std::fs::create_dir_all(db.parent().ok_or(Error::NoHome)?)?;
                copy_db(&src.join(OC_DB), &db)?;
            }
            // the sessions its agents had inside it follow their parent
            let mut family = vec![chat];
            let mut at = 0;
            while at < family.len() {
                let parent = &family[at].0;
                family.extend(all.iter().filter(|(_, p, _)| p.as_ref() == Some(parent)));
                at += 1;
            }
            for (id, _, folder) in family {
                if have.contains(id) {
                    continue;
                }
                let file = tmp.join("session.json");
                oc_run(engine, &tmp, &["session".as_ref(), "export".as_ref(), "--standalone".as_ref(), id.as_ref()], std::fs::File::create(&file)?.into())?;
                // it refuses a folder that is gone; the session then opens in the home folder
                let gone = !Path::new(folder).is_dir();
                let real = directories::BaseDirs::new().ok_or(Error::NoHome)?.home_dir().to_path_buf();
                let folder = if gone { real.as_os_str() } else { folder.as_ref() };
                let args = ["session".as_ref(), "import".as_ref(), "--standalone".as_ref(), "--directory".as_ref(), folder, file.as_os_str()];
                oc_run(engine, dst, &args, std::process::Stdio::null())?;
            }
            done.copied += 1;
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&tmp); // ours, made above
    r.map(|()| done)
}

/// Every session's id, parent and folder.
type OcRow = (String, Option<String>, String);
fn oc_ids(home: &Path) -> Result<Vec<OcRow>, Error> {
    let db = home.join(OC_DB);
    if !db.is_file() {
        return Ok(Vec::new());
    }
    let c = open_ro(&db)?;
    let mut q = c.prepare("select id, parent_id, directory from session_v2")?;
    let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("multiplace-chats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn write(p: PathBuf, s: &[u8]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    #[test]
    fn a_codex_chat_goes_with_all_its_parts_and_only_once() {
        let t = temp("codex");
        let (src, dst) = (t.join("a"), t.join("b"));
        let one = format!("sessions/2026/11/02/rollout-2026-11-02T22-08-44-{A}.jsonl");
        let two = format!("sessions/2026/11/02/rollout-2026-11-02T22-21-09-{A}_{B}.jsonl.zst");
        let old = format!("archived_sessions/rollout-2026-10-02T22-21-09-{B}.jsonl");
        for f in [&one, &two, &old] {
            write(src.join(f), b"x");
        }
        std::fs::create_dir_all(&dst).unwrap();
        let (done, _) = codex_copy(&src, &dst, &[A.into()]).unwrap();
        assert_eq!((done.copied, done.skipped), (1, 0));
        assert!(dst.join(&one).exists() && dst.join(&two).exists() && !dst.join(&old).exists());
        write(dst.join(&one), b"went on here");
        assert_eq!(codex_copy(&src, &dst, &[A.into()]).unwrap().0.skipped, 1);
        assert_eq!(std::fs::read(dst.join(&one)).unwrap(), b"went on here", "a chat already there is left alone");
        assert_eq!(codex_list(&src).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(t);
    }

    #[test]
    fn an_antigravity_chat_brings_its_helpers_project_and_index_entry() {
        let t = temp("ag");
        let (src, dst) = (t.join("a"), t.join("b"));
        let ag = src.join("antigravity");
        for id in [A, B] {
            std::fs::create_dir_all(ag.join("conversations")).unwrap();
            let c = Connection::open(ag.join(format!("conversations/{id}.db"))).unwrap();
            c.execute_batch("create table steps(n); insert into steps values(7)").unwrap();
        }
        write(ag.join(format!("brain/{A}/plan.md")), b"plan");
        write(src.join(format!("config/projects/{B}.json")), br#"{"id":"p","permissionGrants":{"permissionGrants":{"run":1}}}"#);
        let c = Connection::open(ag.join("conversation_summaries.db")).unwrap();
        c.execute_batch(&format!(
            "create table conversation_summaries(conversation_id,title,preview,last_modified_time,workspace_uris,parent_conversation_id,project_id,app_data_dir,raw_summary);
             insert into conversation_summaries values('{A}','Salom','','2026-10-01 11:44:32+00:00','[\"file:///My%20Work\"]','','{B}','antigravity',x'0a0553616c6f6d');
             insert into conversation_summaries values('{B}','','','2026-10-01 11:44:33+00:00','[]','{A}','','antigravity',x'0a00');"
        )).unwrap();
        let l = ag_list(&src).unwrap();
        assert_eq!(l.len(), 1, "a helper is not a chat of its own");
        assert_eq!((l[0].title.as_str(), l[0].folder.as_str(), l[0].updated), ("Salom", "/My Work", 1790855072));

        std::fs::create_dir_all(&dst).unwrap();
        let other = "33333333-3333-4333-8333-333333333333";
        let mut e = Vec::new();
        put(&mut e, 1, other.as_bytes());
        put(&mut e, 2, b"\x0a\x01z");
        let mut idx = Vec::new();
        put(&mut idx, 1, &e);
        write(dst.join("antigravity").join(AG_INDEX), &idx);
        assert_eq!(ag_copy(&src, &dst, &[A.into()]).unwrap().copied, 1);
        let to = dst.join("antigravity");
        assert_eq!(ag_index(&to).unwrap().len(), 3, "what was there stays, both new ones are added");
        assert!(to.join(format!("conversations/{B}.db")).exists());
        assert!(to.join(format!("brain/{A}/plan.md")).exists());
        let p = std::fs::read_to_string(dst.join(format!("config/projects/{B}.json"))).unwrap();
        assert!(!p.contains("run"), "permissions are not handed over");
        assert_eq!(ag_list(&dst).unwrap()[0].title, "Salom", "listed before the app is opened");
        assert_eq!(ag_copy(&src, &dst, &[A.into()]).unwrap().skipped, 1);
        let _ = std::fs::remove_dir_all(t);
    }

    #[test]
    fn an_index_we_cannot_read_is_not_taken_for_an_empty_one() {
        let t = temp("bad");
        write(t.join(AG_INDEX), b"\xff\xff\xff");
        assert!(ag_index(&t).is_err());
        let _ = std::fs::remove_dir_all(t);
    }

    #[test]
    fn a_grok_session_goes_whole_and_only_once() {
        let t = temp("grok");
        let (src, dst) = (t.join("a"), t.join("b"));
        write(src.join(format!("sessions/{A}/meta.json")), br#"{"title":"Salom","updatedAtMs":1797706144364,"isArchived":false,"workspacePaths":["/My Work"]}"#);
        write(src.join(format!("sessions/{B}/meta.json")), b"{}"); // no database: not a session
        write(src.join(format!("projects/My-Work/agent-transcripts/{A}/{A}.jsonl")), b"x");
        // open and not yet written back, as while the app runs
        let c = Connection::open(src.join(format!("sessions/{A}/session.sqlite"))).unwrap();
        c.execute_batch("pragma journal_mode=wal; create table k(n); insert into k values(7)").unwrap();
        let l = grok_list(&src).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].title.as_str(), l[0].folder.as_str(), l[0].updated), ("Salom", "/My Work", 1797706144));
        assert_eq!(grok_copy(&src, &dst, &[A.into()]).unwrap().copied, 1);
        assert_eq!(grok_list(&dst).unwrap(), l);
        let n: i64 = Connection::open(dst.join(format!("sessions/{A}/session.sqlite"))).unwrap().query_row("select n from k", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 7);
        assert!(dst.join(format!("projects/My-Work/agent-transcripts/{A}/{A}.jsonl")).exists());
        assert_eq!(std::fs::read_dir(dst.join("sessions")).unwrap().count(), 1, "nothing half-made is left");
        assert_eq!(grok_copy(&src, &dst, &[A.into()]).unwrap().skipped, 1);
        assert!(grok_copy(&src, &dst, &["../x".into()]).is_err());
        let _ = std::fs::remove_dir_all(t);
    }

    #[test]
    fn a_deepseek_session_is_added_to_the_list_of_its_folder() {
        let t = temp("dsh");
        let (src, dst) = (t.join("a"), t.join("b"));
        let (one, blank) = (format!("session-{A}"), format!("session-{B}"));
        let list = |ids: &[&str], ws: &str| {
            serde_json::to_vec(&serde_json::json!({"unit":{"name":"workspace","version":2},
                "global":{"initialized":true,"workspaceIds":[ws],"archivedSessionIds":[],"pinnedSessionIds":[],"defaultWorkspaceId":ws},
                "tables":{"workspaces":{ws:{"path":"/w","title":"w","sessionIds":ids}}}})).unwrap()
        };
        write(src.join(DSH_LIST), &list(&[&one, &blank], "ws-a"));
        for (id, b) in [(&one, false), (&blank, true)] {
            write(src.join(format!("sessions/--w--/{id}/session.v4.jsonl.zstd")), b"x");
            write(src.join(format!("sessions/--w--/{id}/session.lock")), b"");
            let sum = serde_json::json!({"record":{"rows":{"title":{"val":"Salom"},"sessionListMetadata":{"val":{"blank":b,"lastPromptAt":1797591674481i64}}}}});
            write(src.join(dsh_cache(id)), &serde_json::to_vec(&sum).unwrap());
        }
        let l = dsh_list(&src).unwrap();
        assert_eq!(l.len(), 1, "the empty one is not a session yet");
        assert_eq!((l[0].title.as_str(), l[0].folder.as_str(), l[0].updated), ("Salom", "/w", 1797591674));

        // into a profile that has its own session in the same folder, and into one never opened
        write(dst.join(DSH_LIST), &list(&["session-mine"], "ws-b"));
        for d in [&dst, &t.join("new")] {
            assert_eq!(dsh_copy(&src, d, std::slice::from_ref(&one)).unwrap().copied, 1);
            assert_eq!(dsh_list(d).unwrap(), l);
            assert!(!d.join(format!("sessions/--w--/{one}/session.lock")).exists());
            assert_eq!(dsh_copy(&src, d, std::slice::from_ref(&one)).unwrap().skipped, 1);
        }
        let v = read_json(&dst.join(DSH_LIST)).unwrap();
        assert_eq!(v["tables"]["workspaces"]["ws-b"]["sessionIds"], serde_json::json!([one, "session-mine"]));
        assert_eq!(v["global"]["workspaceIds"], serde_json::json!(["ws-b"]));
        let _ = std::fs::remove_dir_all(t);
    }

    #[test]
    fn only_transcript_names_count() {
        assert_eq!(thread_of(&format!("rollout-2026-11-02T22-08-44-{A}.jsonl")), Some(A));
        assert_eq!(thread_of(&format!("rollout-2026-11-02T22-08-44-{A}_{B}.jsonl.zst")), Some(A));
        assert_eq!(thread_of("rollout-x.jsonl"), None);
        assert_eq!(thread_of("notes.txt"), None);
    }
}
