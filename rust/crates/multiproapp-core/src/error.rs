use thiserror::Error as ThisError;

#[derive(Debug, ThisError)]
pub enum Error {
    #[error("cannot determine your home directory")]
    NoHome,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("chat database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("archive: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("app not found: {0}")]
    AppNotFound(String),
    #[error("launch failed: {0}")]
    LaunchFailed(String),
    #[error("invalid profile name '{0}' (letters, digits, spaces, _ and -; must start alphanumeric)")]
    BadName(String),
    #[error("refusing to touch '{0}': outside the MultiProapp root")]
    OutsideRoot(String),
    #[error("profile '{0}' already exists")]
    Exists(String),
    #[error("no such profile: {0}")]
    NoProfile(String),
    #[error("'{0}' is running — stop it first")]
    Running(String),
    #[error("cannot be sure '{0}' is stopped: {1} process(es) could not be inspected ({2})")]
    Uncertain(String, usize, String),
    #[error("Claude in '{0}' is not signed in, or Claude Code was never opened there. Open its Code tab once, then try again")]
    NoClaudeAccount(String),
    #[error("Claude in '{0}' keeps sessions of several accounts. Open it once, so the signed-in one is known, or choose the account")]
    ManyClaudeAccounts(String),
    #[error("this is not a file of exported Claude sessions: {0}")]
    NotSessions(String),
    #[error("'{0}' is not in the Trash")]
    NotInTrash(String),
    #[error("'{0}' cannot be restored automatically — open it and move what you need back by hand")]
    NotRestorable(String),
}
