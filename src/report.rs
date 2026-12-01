//! Report text, timestamps, and the `CrashReport` handle returned by `init`.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::platform;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrashKind {
    /// A Rust panic was recorded by the panic hook.
    Panic,
    /// The previous run never reported healthy / clean exit (native crash, kill, hang).
    UncleanExit,
}

/// A crash from the previous run, waiting to be shown to the user.
#[derive(Clone, Debug)]
pub struct CrashReport {
    kind: CrashKind,
    text: String,
    path: PathBuf,
}

impl CrashReport {
    pub(crate) fn new(text: String, path: PathBuf) -> Self {
        let kind = if text.lines().any(|l| l == "kind: unclean exit") {
            CrashKind::UncleanExit
        } else {
            CrashKind::Panic
        };
        Self { kind, text, path }
    }

    pub fn kind(&self) -> CrashKind {
        self.kind
    }

    /// Full report text (header, backtrace, recent log, logcat).
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Where the pending report lives on disk until acknowledged.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// One-line summary for a title bar.
    pub fn headline(&self) -> String {
        match self.kind {
            CrashKind::Panic => self
                .text
                .lines()
                .find_map(|l| l.strip_prefix("message: "))
                .map(|m| format!("panic: {m}"))
                .unwrap_or_else(|| "panic (no message)".to_string()),
            CrashKind::UncleanExit => {
                "Previous run ended without finishing startup (native crash, kill, or hang)"
                    .to_string()
            }
        }
    }

    /// Report text cut to `max_chars` for on-screen display.
    pub fn display_text(&self, max_chars: usize) -> String {
        if self.text.chars().count() <= max_chars {
            return self.text.clone();
        }
        let mut s: String = self.text.chars().take(max_chars).collect();
        s.push_str("\n...[cut for display; Copy/Share include the full report]");
        s
    }

    pub fn copy_to_clipboard(&self) -> Result<(), String> {
        platform::copy_to_clipboard(&self.text)
    }

    pub fn share(&self) -> Result<(), String> {
        platform::share_text("Crash report", &self.text)
    }

    /// Move the report to `archive/` so the next launch starts the game normally.
    pub fn acknowledge(&self) -> io::Result<()> {
        let dir = self
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let archive = dir.join(crate::ARCHIVE);
        fs::create_dir_all(&archive)?;
        let slug = match self.kind {
            CrashKind::Panic => "panic",
            CrashKind::UncleanExit => "unclean",
        };
        let dest = archive.join(format!("{:012}-{slug}.txt", unix_now()));
        if fs::rename(&self.path, &dest).is_err() {
            fs::copy(&self.path, &dest)?;
            fs::remove_file(&self.path)?;
        }
        prune(&archive, crate::STATE.get().map(|s| s.keep).unwrap_or(10));
        Ok(())
    }
}

fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut files: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    files.sort();
    if files.len() > keep {
        for p in &files[..files.len() - keep] {
            let _ = fs::remove_file(p);
        }
    }
}

pub(crate) fn header(app: &str, version: &str, extra: &[(String, String)], kind: &str) -> String {
    let mut s = String::new();
    s.push_str("== crashview report ==\n");
    let _ = writeln!(s, "app: {app} {version}");
    let _ = writeln!(s, "kind: {kind}");
    let _ = writeln!(s, "time: {}", iso8601_utc(unix_now()));
    let _ = writeln!(
        s,
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = writeln!(
        s,
        "build: {}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    for (k, v) in extra {
        let _ = writeln!(s, "{k}: {v}");
    }
    s.push('\n');
    s
}

pub(crate) fn section(out: &mut String, title: &str, body: &str) {
    let _ = writeln!(out, "--- {title} ---");
    out.push_str(body.trim_end());
    out.push_str("\n\n");
}

pub(crate) fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Civil-from-days (Howard Hinnant), so we need no date crate.
pub(crate) fn iso8601_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, mi, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Clipboard/intent payloads go through Binder (~1 MB limit); keep the head.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn truncate_for_ipc(text: &str, max: usize) -> Cow<'_, str> {
    if text.len() <= max {
        return Cow::Borrowed(text);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Cow::Owned(format!(
        "{}\n...[truncated, {} bytes omitted]\n",
        &text[..end],
        text.len() - end
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_dates() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso8601_utc(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        let s = "aé".repeat(10);
        let t = truncate_for_ipc(&s, 5);
        assert!(t.starts_with("aéa"));
        assert!(t.contains("truncated"));
        assert!(matches!(
            truncate_for_ipc("short", 100),
            Cow::Borrowed("short")
        ));
    }
}
