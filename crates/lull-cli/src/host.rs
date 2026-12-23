//! The real `Host` implementation for the CLI: stdout/stdin, filesystem, clock, sleep.
//!
//! All OS access is collected here; `lull-core` only sees the `Host` trait.

use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use lull_core::{FsError, Host};

/// Bridge to the real world.
pub struct StdHost {
    start: Instant,
}

impl StdHost {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for StdHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for StdHost {
    fn print(&self, text: &str) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", text);
        let _ = out.flush();
    }

    fn input(&self, prompt: &str) -> Result<String, String> {
        if !prompt.is_empty() {
            let mut out = std::io::stdout().lock();
            let _ = write!(out, "{}", prompt);
            let _ = out.flush();
        }
        let mut line = String::new();
        let stdin = std::io::stdin();
        let mut lock = stdin.lock();
        match lock.read_line(&mut line) {
            Ok(0) => Err("input stream closed".to_string()),
            Ok(_) => {
                while line.ends_with('\n') || line.ends_with('\r') {
                    line.pop();
                }
                Ok(line)
            }
            Err(e) => Err(format!("could not read input: {}", e)),
        }
    }

    fn resolve_module(&self, from: Option<&str>, target: &str) -> Result<String, String> {
        let with_ext = if target.ends_with(".lull") {
            target.to_string()
        } else {
            format!("{}.lull", target)
        };
        let target_path = Path::new(&with_ext);
        let candidate = if target_path.is_absolute() {
            target_path.to_path_buf()
        } else if let Some(from) = from {
            let base = Path::new(from)
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."));
            base.join(target_path)
        } else {
            target_path.to_path_buf()
        };
        Ok(normalize(&candidate))
    }

    fn load_module(&self, resolved: &str) -> Result<String, String> {
        std::fs::read_to_string(resolved).map_err(|e| format!("could not read module: {}: {}", resolved, e))
    }

    fn clock_secs(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn unix_secs(&self) -> f64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(_) => 0.0,
        }
    }

    fn format_date(&self, fmt: Option<&str>) -> String {
        let secs = self.unix_secs().floor() as i64;
        let dt = civil_from_unix(secs);
        match fmt {
            None => format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
            ),
            Some(f) => {
                let mut out = String::with_capacity(f.len() + 8);
                let bytes = f.as_bytes();
                let mut i = 0;
                while i < bytes.len() {
                    if f[i..].starts_with("YYYY") {
                        out.push_str(&format!("{:04}", dt.year));
                        i += 4;
                    } else if f[i..].starts_with("MM") {
                        out.push_str(&format!("{:02}", dt.month));
                        i += 2;
                    } else if f[i..].starts_with("DD") {
                        out.push_str(&format!("{:02}", dt.day));
                        i += 2;
                    } else if f[i..].starts_with("HH") {
                        out.push_str(&format!("{:02}", dt.hour));
                        i += 2;
                    } else if f[i..].starts_with("mm") {
                        out.push_str(&format!("{:02}", dt.minute));
                        i += 2;
                    } else if f[i..].starts_with("ss") {
                        out.push_str(&format!("{:02}", dt.second));
                        i += 2;
                    } else {
                        let ch = f[i..].chars().next().unwrap_or(' ');
                        out.push(ch);
                        i += ch.len_utf8();
                    }
                }
                out
            }
        }
    }

    fn sleep_secs(&self, secs: f64) {
        if secs > 0.0 && secs.is_finite() {
            std::thread::sleep(std::time::Duration::from_secs_f64(secs));
        }
    }

    fn sleep_micros(&self, micros: u64) {
        std::thread::sleep(std::time::Duration::from_micros(micros));
    }

    // --- Opt-in filesystem access (`import("fs")`) ---

    fn fs_read(&self, path: &str) -> Result<String, FsError> {
        std::fs::read_to_string(path).map_err(|e| FsError::Io(e.to_string()))
    }

    fn fs_write(&self, path: &str, text: &str) -> Result<(), FsError> {
        std::fs::write(path, text.as_bytes()).map_err(|e| FsError::Io(e.to_string()))
    }

    fn fs_append(&self, path: &str, text: &str) -> Result<(), FsError> {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| FsError::Io(e.to_string()))?;
        file.write_all(text.as_bytes())
            .map_err(|e| FsError::Io(e.to_string()))
    }

    fn fs_exists(&self, path: &str) -> Result<bool, FsError> {
        Ok(Path::new(path).exists())
    }

    fn fs_remove(&self, path: &str) -> Result<(), FsError> {
        let meta = std::fs::metadata(path).map_err(|e| FsError::Io(e.to_string()))?;
        if meta.is_dir() {
            std::fs::remove_dir(path).map_err(|e| FsError::Io(e.to_string()))
        } else {
            std::fs::remove_file(path).map_err(|e| FsError::Io(e.to_string()))
        }
    }

    fn fs_list_dir(&self, path: &str) -> Result<Vec<String>, FsError> {
        let entries = std::fs::read_dir(path).map_err(|e| FsError::Io(e.to_string()))?;
        let mut names: Vec<String> = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| FsError::Io(e.to_string()))?;
            names.push(entry.file_name().to_string_lossy().to_string());
        }
        names.sort();
        Ok(names)
    }

    fn fs_mkdir(&self, path: &str) -> Result<(), FsError> {
        std::fs::create_dir_all(path).map_err(|e| FsError::Io(e.to_string()))
    }
}

/// Simplifies relative path segments (`..`, `.`) without touching the filesystem.
fn normalize(path: &Path) -> String {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out.to_string_lossy().to_string()
}

struct UtcDateTime {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
}

/// UTC calendar time from Unix seconds (Howard Hinnant's algorithm).
fn civil_from_unix(secs: i64) -> UtcDateTime {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = (rem / 3600) as u32;
    let minute = ((rem % 3600) / 60) as u32;
    let second = (rem % 60) as u32;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as i64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };

    UtcDateTime {
        year,
        month: m as u32,
        day: d as u32,
        hour,
        minute,
        second,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(secs: i64) -> String {
        let d = civil_from_unix(secs);
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            d.year, d.month, d.day, d.hour, d.minute, d.second
        )
    }

    #[test]
    fn civil_from_unix_epoch_and_known_dates() {
        assert_eq!(fmt(0), "1970-01-01 00:00:00");
        assert_eq!(fmt(1_700_000_000), "2023-11-14 22:13:20");
        assert_eq!(fmt(1_709_164_800), "2024-02-29 00:00:00");
    }

    #[test]
    fn civil_from_unix_handles_negative_values() {
        assert_eq!(fmt(-1), "1969-12-31 23:59:59");
        assert_eq!(fmt(-86_400), "1969-12-31 00:00:00");
    }

    #[test]
    fn normalize_resolves_relative_segments() {
        let expected = Path::new("a").join("c.lull").to_string_lossy().to_string();
        assert_eq!(normalize(Path::new("a/b/../c.lull")), expected);
        assert_eq!(normalize(Path::new("./x.lull")), "x.lull");
    }
}
