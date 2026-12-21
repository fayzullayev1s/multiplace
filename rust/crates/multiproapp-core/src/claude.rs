//! Claude Code sessions of the Claude desktop app, and copying them between its profiles.
//!
//! Its own module, because Claude is unlike the apps in `chats`. A session is two things: a small
//! index file inside the profile, `claude-code-sessions/<account>/<organisation>/local_<id>.json`,
//! and its transcript in the person's own `~/.claude`, `projects/<folder>/<cli id>.jsonl` with a
//! folder `<cli id>/` beside it, which every profile shares. An index file copied alone would leave
//! two profiles writing one transcript, so a copy gets new ids and a transcript of its own.
//!
//! The app lists only the folder of the account it is signed into. Switch accounts and the older
//! sessions stay on disk, unseen; that folder is therefore where a copy has to go.
//!
//! Until 0.5.0 this was part of the macOS script, so Windows and Linux had none of it.
use crate::chats::{is_uuid, part, private_dir, read_json, write_json, Chat, Copied};
use crate::{launch, paths, proc, Error};
use serde::Serialize;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const INDEX: &str = "claude-code-sessions";

pub fn is(app: &str) -> bool {
    app.eq_ignore_ascii_case("claude")
}

#[derive(Debug, Serialize)]
pub struct Account {
    /// `<account>/<organisation>`
    pub id: String,
    pub sessions: usize,
    /// Seconds since 1970 of its newest session, 0 when it has none.
    pub last: i64,
    /// The Claude that is open now has written here since it started.
    pub live: bool,
    /// Its newest titles, to tell one from another.
    pub titles: String,
    /// The account Claude is signed into there: the only one it shows.
    pub current: bool,
}

/* ------------------------------------------------------------------ places */

fn clone_data(profile: &str) -> Result<PathBuf, Error> {
    paths::validate_name(profile)?;
    // the folder is `claude` or `Claude`, by the version that made it, and on Linux those differ
    let found = std::fs::read_dir(paths::profiles_root()?).into_iter().flatten().flatten()
        .filter(|e| is(&e.file_name().to_string_lossy()))
        .map(|e| e.path().join(profile).join("data"))
        .find(|d| d.is_dir());
    found.ok_or_else(|| Error::NoProfile(format!("claude/{profile}")))
}

/// The Store build of Claude on Windows is given a private copy of AppData: what it writes to
/// `%APPDATA%\Claude` or into a profile under `%LOCALAPPDATA%` lands in
/// `Packages\Claude_…\LocalCache\{Roaming,Local}\…` instead. Both places are looked at.
fn store_twins(local: &Path, roaming: &Path, dir: &Path) -> Vec<PathBuf> {
    let rel = dir.strip_prefix(local).map(|r| Path::new("Local").join(r))
        .or_else(|_| dir.strip_prefix(roaming).map(|r| Path::new("Roaming").join(r)));
    let Ok(rel) = rel else { return Vec::new() };
    std::fs::read_dir(local.join("Packages")).into_iter().flatten().flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("Claude_"))
        .map(|e| e.path().join("LocalCache").join(&rel))
        .filter(|d| d.is_dir())
        .collect()
}

/// Claude's data folder of a profile, the one it really uses.
fn data_root(profile: &str) -> Result<PathBuf, Error> {
    let dirs = directories::BaseDirs::new().ok_or(Error::NoHome)?;
    // macOS `~/Library/Application Support`, Windows `%APPDATA%`, Linux `~/.config`
    let plain = if profile == "main" { dirs.config_dir().join("Claude") } else { clone_data(profile)? };
    if !cfg!(windows) {
        return Ok(plain);
    }
    let mut all = store_twins(dirs.data_local_dir(), dirs.config_dir(), &plain);
    all.push(plain.clone());
    Ok(newest(all).unwrap_or(plain))
}

/// The folder Claude used last: a reinstall as a Store app leaves the old one behind.
fn newest(all: Vec<PathBuf>) -> Option<PathBuf> {
    all.into_iter().max_by_key(|d| {
        let index = std::fs::read_dir(d.join(INDEX)).into_iter().flatten().flatten().filter_map(|a| modified(&a.path())).max();
        signed_in(d).map(|(t, _)| t).max(index)
    })
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn projects() -> Result<PathBuf, Error> {
    let own = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from);
    let home = || directories::BaseDirs::new().map(|d| d.home_dir().join(".claude"));
    Ok(own.or_else(home).ok_or(Error::NoHome)?.join("projects"))
}

/* ------------------------------------------------------------------ accounts */

/// `<root>/<a>/<b>` folders, with both names.
fn pairs(root: &Path) -> Vec<(String, String, PathBuf)> {
    let subs = |d: &Path| -> Vec<(String, PathBuf)> {
        std::fs::read_dir(d).into_iter().flatten().flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
            .collect()
    };
    subs(root).into_iter().flat_map(|(a, d)| subs(&d).into_iter().map(move |(b, p)| (a.clone(), b, p))).collect()
}

/// Who is signed in, running or not. Claude keeps a few small folders per account beside the
/// sessions and refreshes the signed-in one's on every start. MultiProapp never writes there, so the
/// newest is the account the app opens. Checked 2026-12-16 against Claude's own log.
fn signed_in(data: &Path) -> Option<(SystemTime, String)> {
    [("plugin-list", false), ("scheduled-task-grants", false), ("local-agent-mode-sessions/skills-plugin", true)]
        .into_iter()
        .flat_map(|(base, flip)| pairs(&data.join(base)).into_iter().map(move |(a, b, p)| if flip { (b, a, p) } else { (a, b, p) }))
        .filter(|(a, b, _)| is_uuid(a) && is_uuid(b))
        .filter_map(|(a, b, p)| Some((modified(&p)?, format!("{a}/{b}"))))
        .max()
}

struct Session {
    file: PathBuf,
    account: String,
    json: serde_json::Value,
}

impl Session {
    fn updated(&self) -> i64 {
        let at = |k: &str| self.json[k].as_i64().filter(|t| *t > 0);
        at("lastActivityAt").or_else(|| at("createdAt")).unwrap_or(0) / 1000
    }
    fn title(&self) -> String {
        self.json["title"].as_str().unwrap_or("").to_string()
    }
    fn id(&self) -> String {
        format!("{}/{}", self.account, self.file.file_stem().unwrap_or_default().to_string_lossy())
    }
}

fn all_in(data: &Path) -> Vec<Session> {
    let mut v = Vec::new();
    for (a, b, dir) in pairs(&data.join(INDEX)) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("local_") && name.ends_with(".json") {
                if let Ok(json) = read_json(&e.path()) {
                    v.push(Session { file: e.path(), account: format!("{a}/{b}"), json });
                }
            }
        }
    }
    v
}

fn accounts_in(data: &Path, since: Option<SystemTime>) -> Vec<Account> {
    let current = signed_in(data).map(|(_, id)| id);
    let mut ids: Vec<String> = pairs(&data.join(INDEX)).into_iter().map(|(a, b, _)| format!("{a}/{b}")).collect();
    // listed even before its first session: it is where copies must go
    ids.extend(current.clone().filter(|c| !ids.contains(c)));
    let mut all = all_in(data);
    all.sort_by_key(|s| std::cmp::Reverse(s.updated()));
    let mut v: Vec<Account> = ids.into_iter().map(|id| {
        let own: Vec<&Session> = all.iter().filter(|s| s.account == id).collect();
        Account {
            sessions: own.len(),
            last: own.first().map_or(0, |s| s.updated()),
            // copies keep the time of their source, so they never pass as the app's own writing
            live: since.is_some_and(|t| own.iter().any(|s| modified(&s.file).is_some_and(|m| m >= t))),
            titles: own.iter().take(3).map(|s| s.title().chars().take(40).collect::<String>()).collect::<Vec<_>>().join(" | "),
            current: current.as_ref() == Some(&id),
            id,
        }
    }).collect();
    v.sort_by_key(|a| std::cmp::Reverse((a.current, a.live, a.sessions, a.last)));
    v
}

pub fn accounts(profile: &str) -> Result<Vec<Account>, Error> {
    let started = if profile == "main" {
        launch::resolve_app("Claude").ok().and_then(|a| proc::main_app_started(&a))
    } else {
        proc::started(&clone_data(profile)?)
    };
    Ok(accounts_in(&data_root(profile)?, started.map(|s| UNIX_EPOCH + std::time::Duration::from_secs(s))))
}

/* ------------------------------------------------------------------ list and copy */

pub fn list(profile: &str) -> Result<Vec<Chat>, Error> {
    Ok(list_in(&data_root(profile)?))
}

/// The id is `<account>/<organisation>/local_…`: the same session can lie in two account folders.
fn list_in(data: &Path) -> Vec<Chat> {
    let mut v: Vec<Chat> = all_in(data).into_iter().map(|s| Chat {
        id: s.id(),
        title: s.title(),
        updated: s.updated(),
        folder: s.json["cwd"].as_str().unwrap_or("").to_string(),
        archived: s.json["isArchived"] == true,
    }).collect();
    v.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
    v
}

/// Claude may stay open meanwhile: every copy is a new file, and it shows after a restart.
/// `to_account` is needed only to copy between two accounts of one profile.
pub fn copy(from: &str, to: &str, ids: &[String], to_account: Option<&str>) -> Result<Copied, Error> {
    if from == to && to_account.is_none() {
        return Err(Error::Exists(format!("claude/{to}")));
    }
    copy_in(&data_root(from)?, &data_root(to)?, &projects()?, ids, to_account, to)
}

/// The folder copies go to. Guessing the newest one once put copies where the app never looks, so
/// without a signed-in account and with several folders the person has to choose.
fn target(data: &Path, want: Option<&str>, name: &str) -> Result<PathBuf, Error> {
    let current = signed_in(data).map(|(_, id)| id);
    let known: Vec<String> = pairs(&data.join(INDEX)).into_iter().map(|(a, b, _)| format!("{a}/{b}")).collect();
    let id = match want {
        Some(w) if known.iter().any(|k| k == w) || current.as_deref() == Some(w) => w.to_string(),
        Some(w) => return Err(Error::NoProfile(format!("{name}: {w}"))),
        None => match (current, known.as_slice()) {
            (Some(c), _) => c,
            (None, [one]) => one.clone(),
            (None, []) => return Err(Error::NoClaudeAccount(name.into())),
            (None, _) => return Err(Error::ManyClaudeAccounts(name.into())),
        },
    };
    let dir = data.join(INDEX).join(id);
    private_dir(&dir)?;
    Ok(dir)
}

fn copy_in(src: &Path, dst: &Path, projects: &Path, ids: &[String], account: Option<&str>, name: &str) -> Result<Copied, Error> {
    let to = target(dst, account, name)?;
    let all = all_in(src);
    let mut done = Copied::default();
    let mut new_id = ids_maker()?;
    for id in ids {
        let Some(s) = all.iter().find(|s| s.id() == *id) else { continue };
        if s.file.parent() == Some(to.as_path()) {
            done.skipped += 1;
            continue;
        }
        let (mut json, session) = (s.json.clone(), format!("local_{}", new_id()?));
        if let Some(old) = s.json["cliSessionId"].as_str().filter(|c| is_uuid(c)) {
            let new = new_id()?;
            copy_transcript(projects, projects, old, &new)?;
            json["cliSessionId"] = new.clone().into();
            if json["lastAssistantCliSessionId"] == old {
                json["lastAssistantCliSessionId"] = new.into();
            }
        }
        json["sessionId"] = session.clone().into();
        // last: a copy cut short is a transcript nobody lists, not a session that cannot be opened
        let file = to.join(format!("{session}.json"));
        write_json(&file, &json)?;
        keep_time(&s.file, &file);
        done.copied += 1;
    }
    Ok(done)
}

/// Found by its name, not worked out from the working folder: Claude shortens the names of long
/// folders, and a session that moved to another folder keeps its first one.
fn copy_transcript(from: &Path, to: &Path, old: &str, new: &str) -> Result<(), Error> {
    for p in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let to = to.join(p.file_name());
        let (file, side) = (p.path().join(format!("{old}.jsonl")), p.path().join(old));
        // its long outputs and sub-agents, which the transcript names by this folder
        if side.is_dir() {
            swap_tree(&side, &to.join(new), old, new)?;
        }
        if file.is_file() {
            std::fs::create_dir_all(&to)?;
            swap_file(&file, &to.join(format!("{new}.jsonl")), old, new)?;
        }
    }
    Ok(())
}

fn swap_tree(from: &Path, to: &Path, old: &str, new: &str) -> Result<(), Error> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (kind, dest) = (e.file_type()?, to.join(e.file_name().to_string_lossy().replace(old, new)));
        if kind.is_dir() {
            swap_tree(&e.path(), &dest, old, new)?;
        } else if kind.is_file() {
            swap_file(&e.path(), &dest, old, new)?;
        } // links are left behind: they may lead anywhere
    }
    Ok(())
}

/// Copy a file with one id put for another. Line by line: a transcript can be hundreds of megabytes.
/// The ids are equally long, so a file of any other kind keeps its shape.
fn swap_file(from: &Path, to: &Path, old: &str, new: &str) -> Result<(), Error> {
    let (old, new) = (old.as_bytes(), new.as_bytes());
    let mut r = std::io::BufReader::new(std::fs::File::open(from)?);
    let mut w = std::io::BufWriter::new(std::fs::File::create(part(to))?);
    let mut line = Vec::new();
    while { line.clear(); r.read_until(b'\n', &mut line)? > 0 } {
        let mut i = 0;
        while i + old.len() <= line.len() {
            if line[i..].starts_with(old) {
                line[i..i + old.len()].copy_from_slice(new);
                i += old.len();
            } else {
                i += 1;
            }
        }
        w.write_all(&line)?;
    }
    w.into_inner().map_err(|e| e.into_error())?;
    std::fs::rename(part(to), to)?;
    keep_time(from, to);
    Ok(())
}

/* ------------------------------------------------------------------ to a file and back

   A `.tar.gz` with `manifest.json`, `index/local_….json` and `transcripts/<folder>/<cli id>.jsonl`, as
   the macOS script made it, so files of older versions can still be read. */

const KIND: &str = "claude-code-sessions";

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct Exported {
    pub sessions: usize,
    /// Of them, how many had no transcript on this computer.
    pub bare: usize,
}

pub fn export(profile: &str, out: &Path, ids: &[String]) -> Result<Exported, Error> {
    let r = export_in(&data_root(profile)?, &projects()?, out, ids);
    if r.is_err() {
        let _ = std::fs::remove_file(part(out));
    }
    r
}

type Tar = tar::Builder<flate2::write::GzEncoder<std::io::BufWriter<std::fs::File>>>;

fn export_in(data: &Path, projects: &Path, out: &Path, ids: &[String]) -> Result<Exported, Error> {
    let all = all_in(data);
    let gz = flate2::write::GzEncoder::new(std::io::BufWriter::new(std::fs::File::create(part(out))?), flate2::Compression::default());
    let mut tar = Tar::new(gz);
    let manifest = serde_json::json!({"multiproapp": crate::VERSION, "app": "claude", "kind": KIND}).to_string();
    let mut h = tar::Header::new_gnu();
    h.set_size(manifest.len() as u64);
    h.set_mode(0o600);
    tar.append_data(&mut h, "manifest.json", manifest.as_bytes())?;
    let mut done = Exported::default();
    for id in ids {
        let s = all.iter().find(|s| s.id() == *id).ok_or_else(|| Error::NoProfile(id.clone()))?;
        add_file(&mut tar, &s.file, &format!("index/{}", s.file.file_name().unwrap_or_default().to_string_lossy()))?;
        let mut found = false;
        if let Some(cli) = s.json["cliSessionId"].as_str().filter(|c| is_uuid(c)) {
            for p in std::fs::read_dir(projects).into_iter().flatten().flatten() {
                let at = format!("transcripts/{}/{cli}", p.file_name().to_string_lossy());
                let (file, side) = (p.path().join(format!("{cli}.jsonl")), p.path().join(cli));
                if side.is_dir() {
                    add_tree(&mut tar, &side, &at)?;
                }
                if file.is_file() {
                    add_file(&mut tar, &file, &format!("{at}.jsonl"))?;
                    found = true;
                }
            }
        }
        done.sessions += 1;
        done.bare += usize::from(!found);
    }
    tar.into_inner()?.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    std::fs::rename(part(out), out)?;
    Ok(done)
}

/// No more than the size it had at the start: an open session goes on growing while it is read.
fn add_file(tar: &mut Tar, from: &Path, name: &str) -> Result<(), Error> {
    use std::io::Read;
    let f = std::fs::File::open(from)?;
    let m = f.metadata()?;
    let mut h = tar::Header::new_gnu();
    h.set_metadata(&m);
    h.set_mode(0o600);
    tar.append_data(&mut h, name, f.take(m.len()))?;
    Ok(())
}

fn add_tree(tar: &mut Tar, from: &Path, name: &str) -> Result<(), Error> {
    for e in std::fs::read_dir(from)?.flatten() {
        let (kind, name) = (e.file_type()?, format!("{name}/{}", e.file_name().to_string_lossy()));
        if kind.is_dir() {
            add_tree(tar, &e.path(), &name)?;
        } else if kind.is_file() {
            add_file(tar, &e.path(), &name)?;
        }
    }
    Ok(())
}

/// A session already in the destination is left alone. One whose transcript is on this computer already
/// (the file was made here) comes in as an independent copy.
pub fn import(profile: &str, file: &Path) -> Result<Copied, Error> {
    let (data, projects) = (data_root(profile)?, projects()?);
    let stage = std::env::temp_dir().join(format!("multiproapp-import-{}-{}", std::process::id(), ids_maker()?()?));
    private_dir(&stage)?;
    let r = unpack(file, &stage).and_then(|()| import_in(&stage, &data, &projects, profile));
    let _ = std::fs::remove_dir_all(&stage);
    r
}

fn unpack(file: &Path, stage: &Path) -> Result<(), Error> {
    let bad = |e: std::io::Error| Error::NotSessions(e.to_string());
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(std::fs::File::open(file)?)));
    for e in tar.entries().map_err(bad)? {
        let mut e = e.map_err(bad)?;
        if !e.header().entry_type().is_file() {
            continue; // folders come with their files; links may lead anywhere
        }
        let name = e.path().map_err(bad)?.into_owned();
        let mut to = stage.to_path_buf();
        for c in name.components() {
            match c {
                std::path::Component::CurDir => {}
                std::path::Component::Normal(n) if !n.to_string_lossy().contains([':', '\\']) => to.push(n),
                _ => return Err(Error::NotSessions(name.display().to_string())),
            }
        }
        std::fs::create_dir_all(to.parent().unwrap_or(stage))?;
        let mut w = std::fs::File::create(&to)?;
        std::io::copy(&mut e, &mut w).map_err(bad)?;
        if let Ok(t) = e.header().mtime() {
            let _ = w.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(t));
        }
    }
    let kind = read_json(&stage.join("manifest.json")).map(|m| m["kind"] == KIND);
    if !kind.unwrap_or(false) { return Err(Error::NotSessions(file.display().to_string())) }
    Ok(())
}

fn import_in(stage: &Path, data: &Path, projects: &Path, name: &str) -> Result<Copied, Error> {
    let to = target(data, None, name)?;
    let mut done = Copied::default();
    let mut new_id = ids_maker()?;
    for e in std::fs::read_dir(stage.join("index")).into_iter().flatten().flatten() {
        let mut file = e.file_name().to_string_lossy().to_string();
        if !file.starts_with("local_") || !file.ends_with(".json") {
            continue;
        }
        if to.join(&file).exists() {
            done.skipped += 1;
            continue;
        }
        let mut json = read_json(&e.path())?;
        if let Some(old) = json["cliSessionId"].as_str().filter(|c| is_uuid(c)).map(String::from) {
            let here = std::fs::read_dir(projects).into_iter().flatten().flatten().any(|p| p.path().join(format!("{old}.jsonl")).exists());
            let new = if here { new_id()? } else { old.clone() };
            copy_transcript(&stage.join("transcripts"), projects, &old, &new)?;
            if here {
                let session = format!("local_{}", new_id()?);
                file = format!("{session}.json");
                json["sessionId"] = session.into();
                if json["lastAssistantCliSessionId"] == old.as_str() {
                    json["lastAssistantCliSessionId"] = new.clone().into();
                }
                json["cliSessionId"] = new.into();
            }
        }
        write_json(&to.join(&file), &json)?;
        keep_time(&e.path(), &to.join(&file));
        done.copied += 1;
    }
    Ok(done)
}

fn keep_time(from: &Path, to: &Path) {
    if let Some(t) = modified(from) {
        let _ = std::fs::File::options().write(true).open(to).and_then(|f| f.set_modified(t));
    }
}

/// Random ids from SQLite, which is in the program already.
fn ids_maker() -> Result<impl FnMut() -> Result<String, Error>, Error> {
    let db = rusqlite::Connection::open_in_memory()?;
    Ok(move || {
        let h: String = db.query_row("select lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        Ok(format!("{}-{}-4{}-a{}-{}", &h[..8], &h[8..12], &h[13..16], &h[17..20], &h[20..]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const CLI: &str = "33333333-3333-4333-8333-333333333333";

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("multiproapp-claude-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn write(p: PathBuf, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }
    fn session(data: &Path, account: &str) -> String {
        let j = json!({"sessionId":"local_x","cliSessionId":CLI,"lastAssistantCliSessionId":CLI,"cwd":"C:\\work","title":"Apples","lastActivityAt":5000,"other":[1]});
        write(data.join(INDEX).join(account).join("local_x.json"), &j.to_string());
        format!("{account}/local_x")
    }

    #[test]
    fn a_copy_has_its_own_ids_and_transcript_and_goes_to_the_signed_in_account() {
        let t = temp("copy");
        let (src, dst, pro) = (t.join("a"), t.join("b"), t.join("projects"));
        let id = session(&src, &format!("{A}/{A}"));
        let line = format!("{{\"sessionId\":\"{CLI}\",\"file\":\"C--work/{CLI}/tool-results/1.txt\"}}\n");
        write(pro.join(format!("C--work/{CLI}.jsonl")), &line.repeat(2));
        write(pro.join(format!("C--work/{CLI}/tool-results/1.txt")), "long");
        write(pro.join(format!("C--work/{CLI}/subagents/agent-1.jsonl")), &line);
        // an older account's folder is there too, and this one has no session yet
        std::fs::create_dir_all(dst.join(INDEX).join(format!("{A}/{A}"))).unwrap();
        std::fs::create_dir_all(dst.join(format!("plugin-list/{B}/{B}"))).unwrap();

        let done = copy_in(&src, &dst, &pro, std::slice::from_ref(&id), None, "Work").unwrap();
        assert_eq!((done.copied, done.skipped), (1, 0));
        let got = all_in(&dst);
        assert_eq!((got.len(), got[0].account.as_str()), (1, format!("{B}/{B}").as_str()));
        let new = got[0].json["cliSessionId"].as_str().unwrap();
        assert!(is_uuid(new) && new != CLI && got[0].json["lastAssistantCliSessionId"] == new);
        assert_eq!(got[0].json["sessionId"].as_str().unwrap(), got[0].file.file_stem().unwrap().to_str().unwrap());
        assert_eq!(got[0].json["other"], json!([1]), "what we do not know is kept");
        let text = std::fs::read_to_string(pro.join(format!("C--work/{new}.jsonl"))).unwrap();
        assert_eq!(text, line.replace(CLI, new).repeat(2));
        assert!(pro.join(format!("C--work/{new}/tool-results/1.txt")).exists());
        assert!(!std::fs::read_to_string(pro.join(format!("C--work/{new}/subagents/agent-1.jsonl"))).unwrap().contains(CLI));
        assert_eq!(std::fs::read_to_string(pro.join(format!("C--work/{CLI}.jsonl"))).unwrap(), line.repeat(2), "the original stays");
        assert_eq!(list_in(&dst)[0].updated, 5);
        let _ = std::fs::remove_dir_all(t);
    }

    #[test]
    fn a_file_brings_sessions_to_another_computer_and_makes_a_copy_on_the_same_one() {
        let t = temp("file");
        let (src, pro, file) = (t.join("a"), t.join("projects"), t.join("s.tar.gz"));
        let id = session(&src, &format!("{A}/{A}"));
        write(pro.join(format!("C--work/{CLI}.jsonl")), &format!("{CLI} one\n"));
        write(pro.join(format!("C--work/{CLI}/tool-results/1.txt")), "long");
        assert_eq!(export_in(&src, &pro, &file, &[id]).unwrap(), Exported { sessions: 1, bare: 0 });
        assert!(!part(&file).exists());

        let there = |n: &str| { let d = t.join(n); std::fs::create_dir_all(d.join(format!("plugin-list/{B}/{B}"))).unwrap(); d };
        let bring = |n: &str, data: &Path, pro: &Path| { let s = t.join(n); std::fs::create_dir_all(&s).unwrap(); unpack(&file, &s).unwrap(); import_in(&s, data, pro, "W").unwrap() };
        let (far, far_pro) = (there("far"), t.join("far-projects"));
        assert_eq!(bring("s1", &far, &far_pro).copied, 1);
        assert_eq!(all_in(&far)[0].json["cliSessionId"], CLI, "another computer keeps the ids");
        assert_eq!(std::fs::read_to_string(far_pro.join(format!("C--work/{CLI}.jsonl"))).unwrap(), format!("{CLI} one\n"));
        assert!(far_pro.join(format!("C--work/{CLI}/tool-results/1.txt")).exists());
        assert_eq!(bring("s2", &far, &far_pro), Copied { skipped: 1, ..Default::default() });

        let near = there("near");
        assert_eq!(bring("s3", &near, &pro).copied, 1);
        let new = all_in(&near)[0].json["cliSessionId"].as_str().unwrap().to_string();
        assert!(new != CLI && pro.join(format!("C--work/{new}.jsonl")).exists(), "never two clones on one transcript");
        let _ = std::fs::remove_dir_all(t);
    }

    #[test]
    fn a_file_that_leads_outside_or_is_something_else_is_refused() {
        let t = temp("bad");
        let make = |name: &str, body: &str| {
            let f = t.join("x.tar.gz");
            let mut b = tar::Builder::new(flate2::write::GzEncoder::new(std::fs::File::create(&f).unwrap(), flate2::Compression::fast()));
            let mut h = tar::Header::new_gnu();
            h.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes()); // the library itself refuses `..`
            h.set_size(body.len() as u64);
            h.set_cksum();
            b.append(&h, body.as_bytes()).unwrap();
            b.into_inner().unwrap().finish().unwrap();
            f
        };
        let s = t.join("in/stage");
        std::fs::create_dir_all(&s).unwrap();
        assert!(matches!(unpack(&make("../../out.txt", "x"), &s), Err(Error::NotSessions(_))));
        assert!(!t.join("out.txt").exists());
        assert!(unpack(&make("manifest.json", r#"{"kind":"other"}"#), &s).is_err());
        assert!(unpack(&make("./manifest.json", r#"{"kind":"claude-code-sessions"}"#), &s).is_ok(), "as the script names them");
        std::fs::write(t.join("y"), "text").unwrap();
        assert!(unpack(&t.join("y"), &s).is_err());
        let _ = std::fs::remove_dir_all(t);
    }

    #[test]
    fn without_a_signed_in_account_nothing_is_guessed() {
        let t = temp("target");
        assert!(matches!(target(&t, None, "W"), Err(Error::NoClaudeAccount(_))));
        let id = session(&t, &format!("{A}/{A}"));
        assert!(target(&t, None, "W").is_ok());
        std::fs::create_dir_all(t.join(INDEX).join(format!("{B}/{B}"))).unwrap();
        assert!(matches!(target(&t, None, "W"), Err(Error::ManyClaudeAccounts(_))));
        assert!(target(&t, Some("../../x"), "W").is_err());
        // between two accounts of one install, and not onto itself
        let to = |acct: String| copy_in(&t, &t, &t.join("projects"), std::slice::from_ref(&id), Some(&acct), "W").unwrap();
        assert_eq!(to(format!("{B}/{B}")).copied, 1);
        assert_eq!(to(format!("{A}/{A}")).skipped, 1);
        assert_eq!(accounts_in(&t, None).len(), 2);
        let _ = std::fs::remove_dir_all(t);
    }

    #[test]
    fn a_store_build_is_found_in_its_private_folder() {
        let t = temp("store");
        let (local, roaming) = (t.join("Local"), t.join("Roaming"));
        let cache = local.join("Packages/Claude_abc/LocalCache");
        let profile = local.join("MultiProapp/Profiles/claude/Work/data");
        for d in [cache.join("Local/MultiProapp/Profiles/claude/Work/data"), cache.join("Roaming/Claude"), roaming.join("Claude"), profile.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        assert_eq!(store_twins(&local, &roaming, &profile), [cache.join("Local/MultiProapp/Profiles/claude/Work/data")]);
        let main = store_twins(&local, &roaming, &roaming.join("Claude"));
        assert_eq!(main, [cache.join("Roaming/Claude")]);
        assert!(store_twins(&local, &roaming, &t.join("elsewhere")).is_empty());
        // the one with an account is the one in use
        std::fs::create_dir_all(main[0].join(format!("plugin-list/{A}/{A}"))).unwrap();
        assert_eq!(newest(vec![main[0].clone(), roaming.join("Claude")]), Some(main[0].clone()));
        let _ = std::fs::remove_dir_all(t);
    }
}
