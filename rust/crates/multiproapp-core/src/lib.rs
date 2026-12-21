//! MultiProapp engine — one implementation for macOS, Windows and Linux.
//!
//! This exists because maintaining a second hand-written implementation per OS produced bugs that
//! could not be tested away: a PowerShell port that swept the Windows credential vault into a backup
//! archive, and a shell profile-matcher that reported stopped profiles as running.
pub mod adapter;
pub mod appdata;
pub mod archive;
pub mod batch;
pub mod chats;
pub mod claude;
pub mod error;
pub mod icons;
pub mod installed;
pub mod launch;
pub mod paths;
pub mod proc;
pub mod profile;
pub mod trash;
#[cfg(windows)]
mod winquit;

pub use error::Error;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
