//! The `Host` trait: the single point of contact between `lull-core` and the outside world.
//!
//! `lull-core` never calls stdio, the file system, the clock, or OS sleep directly;
//! all external interaction goes through this trait.
//!
//! Filesystem access for `import("fs")` is **opt-in**: every filesystem method
//! has a default implementation that refuses access with [`FsError::Denied`],
//! so existing embedded and sandbox hosts stay locked down without changes.

use std::fmt;

/// Result of an operation on the `Host` filesystem surface.
///
/// `Denied` means the host does not expose filesystem access (the default);
/// `Io` carries an operating-system error message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsError {
    /// The host has not opted in to filesystem access.
    Denied,
    /// An I/O error reported by the host.
    Io(String),
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FsError::Denied => f.write_str("filesystem access is disabled by this Host"),
            FsError::Io(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for FsError {}

/// Bridge to the outside world. Because it is `Send + Sync + 'static`, it can be
/// shared across threads via `Arc<dyn Host>` (Phase 3 `task`).
pub trait Host: Send + Sync + 'static {
    /// Writes a single line of text (`print`).
    fn print(&self, text: &str);

    /// Reads one line from the user (`input`).
    fn input(&self, prompt: &str) -> Result<String, String>;

    /// Returns the resolved path of the `target` module when looked up from the `from` file.
    fn resolve_module(&self, from: Option<&str>, target: &str) -> Result<String, String>;

    /// Reads the source text of a resolved module.
    fn load_module(&self, resolved: &str) -> Result<String, String>;

    /// Monotonic clock (seconds).
    fn clock_secs(&self) -> f64;

    /// Unix timestamp (seconds).
    fn unix_secs(&self) -> f64;

    /// Formatted date/time (default UTC `YYYY-MM-DD HH:mm:ss`).
    fn format_date(&self, fmt: Option<&str>) -> String;

    /// Sleep for a number of seconds.
    fn sleep_secs(&self, secs: f64);

    /// Sleep for a number of microseconds (`loop(microseconds)`).
    fn sleep_micros(&self, micros: u64);

    // --- Opt-in filesystem access (`import("fs")`) ---
    // The defaults deny access so sandbox hosts remain locked down.

    /// Reads a UTF-8 text file (`fs.read`).
    fn fs_read(&self, _path: &str) -> Result<String, FsError> {
        Err(FsError::Denied)
    }

    /// Writes a UTF-8 text file, creating or truncating it (`fs.write`).
    fn fs_write(&self, _path: &str, _text: &str) -> Result<(), FsError> {
        Err(FsError::Denied)
    }

    /// Appends UTF-8 text to a file (`fs.append`).
    fn fs_append(&self, _path: &str, _text: &str) -> Result<(), FsError> {
        Err(FsError::Denied)
    }

    /// Reports whether a path exists (`fs.exists`).
    fn fs_exists(&self, _path: &str) -> Result<bool, FsError> {
        Err(FsError::Denied)
    }

    /// Removes a file or empty directory (`fs.remove`).
    fn fs_remove(&self, _path: &str) -> Result<(), FsError> {
        Err(FsError::Denied)
    }

    /// Lists directory entry names, sorted (`fs.listDir`).
    fn fs_list_dir(&self, _path: &str) -> Result<Vec<String>, FsError> {
        Err(FsError::Denied)
    }

    /// Creates a directory and any missing parents (`fs.mkdir`).
    fn fs_mkdir(&self, _path: &str) -> Result<(), FsError> {
        Err(FsError::Denied)
    }
}
