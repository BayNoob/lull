//! The `Host` trait: the single point of contact between `lull-core` and the outside world.
//!
//! `lull-core` never calls stdio, the file system, the clock, or OS sleep directly;
//! all external interaction goes through this trait.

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
}
