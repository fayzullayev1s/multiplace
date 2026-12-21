//! Claude sessions through the same calls the window makes, with folders as they really are on this
//! system. One test, because it sets the places by environment variables.
use multiproapp_core::{chats, claude};
use std::path::Path;

const ACCT: &str = "11111111-1111-4111-8111-111111111111/22222222-2222-4222-8222-222222222222";
const OTHER: &str = "44444444-4444-4444-8444-444444444444/55555555-5555-4555-8555-555555555555";
const CLI: &str = "33333333-3333-4333-8333-333333333333";

fn write(p: &Path, s: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, s).unwrap();
}

#[test]
fn a_session_goes_from_one_clone_to_another_account() {
    let t = std::env::temp_dir().join(format!("multiproapp-claude-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    std::env::set_var("MULTIPROAPP_HOME", t.join("mp"));
    std::env::set_var("CLAUDE_CONFIG_DIR", t.join("dot-claude"));
    // `Claude` on Windows and Linux, `claude` from the older macOS versions
    let clone = |n: &str| t.join("mp/Profiles/Claude").join(n).join("data");
    let work = if cfg!(windows) { "C:\\Users\\me\\work" } else { "/home/me/work" };
    let folder = if cfg!(windows) { "C--Users-me-work" } else { "-home-me-work" };
    let index = serde_json::json!({"sessionId":"local_a","cliSessionId":CLI,"cwd":work,"title":"Apples","lastActivityAt":1_797_000_000_000i64});
    write(&clone("A").join("claude-code-sessions").join(ACCT).join("local_a.json"), &index.to_string());
    std::fs::create_dir_all(clone("B").join("plugin-list").join(OTHER)).unwrap();
    let words = t.join("dot-claude/projects").join(folder);
    write(&words.join(format!("{CLI}.jsonl")), &format!("{{\"sessionId\":\"{CLI}\",\"text\":\"olma\"}}\r\n"));

    let from = chats::list("Claude", "A").unwrap();
    assert_eq!((from.len(), from[0].title.as_str(), from[0].folder.as_str()), (1, "Apples", work));
    assert!(chats::list("Claude", "B").unwrap().is_empty());
    assert!(claude::accounts("B").unwrap()[0].current);

    assert_eq!(chats::copy("Claude", "A", "B", &[from[0].id.clone()]).unwrap().copied, 1);
    let to = chats::list("Claude", "B").unwrap();
    assert_eq!((to.len(), to[0].title.as_str(), to[0].updated), (1, "Apples", from[0].updated));
    assert!(to[0].id.starts_with(OTHER));
    assert_eq!(chats::list("Claude", "A").unwrap(), from, "the original stays");
    let files: Vec<String> = std::fs::read_dir(&words).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(files.len(), 2, "two transcripts and nothing half-written: {files:?}");
    assert!(chats::copy("Claude", "A", "A", &[from[0].id.clone()]).is_err());
    std::fs::remove_dir_all(t).unwrap();
}
