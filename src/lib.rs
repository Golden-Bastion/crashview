//! # crashview
//!
//! Two stages: capture the crash to disk while the app dies, then show it on
//! the next launch from a separate code path. See README.md for wiring.
//!
//! ```ignore
//! fn main() {
//!     let cfg = crashview::Config::new("my-game", env!("CARGO_PKG_VERSION"));
//!     if let Some(report) = crashview::init(cfg) {
//!         crashview::viewer::run(report); // needs the `viewer` feature
//!         return;
//!     }
//!     // ... build and run the real game; call crashview::mark_healthy()
//!     // once it is up (or add crashview::viewer::CrashviewHealthyPlugin).
//! }
//! ```

mod logbuf;
mod platform;
mod report;
#[cfg(feature = "viewer")]
pub mod viewer;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub use logbuf::log_line;
#[cfg(feature = "tracing")]
pub use logbuf::{log_layer, RingLayer};
pub use platform::{copy_to_clipboard, restart_app, share_text};
pub use report::{CrashKind, CrashReport};

const PENDING: &str = "pending.txt";
const SENTINEL: &str = "running.lock";
const ARCHIVE: &str = "archive";

/// How "the previous run died without a Rust panic" is detected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SentinelMode {
    /// No lock file. Only Rust panics are reported.
    Off,
    /// Lock file exists from `init` until `mark_healthy()`. Catches crashes
    /// and hangs during startup (the "I just added a thing and it won't
    /// launch" case) without false alarms when Android kills a backgrounded app.
    Startup,
    /// Lock file exists until `mark_clean_exit()`. On Android the OS often
    /// kills backgrounded apps without a clean exit, so expect false alarms.
    Session,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub app_name: String,
    pub app_version: String,
    /// Base directory. `None` = Android files dir, or the OS per-user data dir.
    pub data_dir: Option<PathBuf>,
    pub sentinel: SentinelMode,
    /// Lines kept in the recent-log ring buffer.
    pub log_lines: usize,
    /// Acknowledged reports kept in `archive/`.
    pub keep_archived: usize,
    /// Extra `key: value` lines for the report header (build id, gpu, ...).
    pub extra: Vec<(String, String)>,
    /// Default true. In `init()`, sets `RUST_BACKTRACE=full` and
    /// `BEVY_BACKTRACE=full` if you haven't set them yourself, and writes the
    /// unfiltered backtrace into reports. Must run before the first backtrace
    /// is captured (std caches the env check), so call `init()` first in `main()`.
    pub full_backtraces: bool,
}

impl Config {
    pub fn new(app_name: impl Into<String>, app_version: impl Into<String>) -> Self {
        Self {
            app_name: app_name.into(),
            app_version: app_version.into(),
            data_dir: None,
            sentinel: SentinelMode::Startup,
            log_lines: 300,
            keep_archived: 10,
            extra: Vec::new(),
            full_backtraces: true,
        }
    }
    pub fn data_dir(mut self, p: impl Into<PathBuf>) -> Self {
        self.data_dir = Some(p.into());
        self
    }
    pub fn sentinel(mut self, m: SentinelMode) -> Self {
        self.sentinel = m;
        self
    }
    pub fn log_lines(mut self, n: usize) -> Self {
        self.log_lines = n;
        self
    }
    pub fn keep_archived(mut self, n: usize) -> Self {
        self.keep_archived = n;
        self
    }
    pub fn full_backtraces(mut self, on: bool) -> Self {
        self.full_backtraces = on;
        self
    }
    pub fn extra(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.extra.push((k.into(), v.into()));
        self
    }
}

pub(crate) struct State {
    pub dir: PathBuf,
    pub mirror: Option<PathBuf>,
    pub app_name: String,
    pub app_version: String,
    pub extra: Vec<(String, String)>,
    pub sentinel: SentinelMode,
    pub keep: usize,
    pub full_backtraces: bool,
    /// True when a pending report exists: we are only showing it, so the hook
    /// must not overwrite it and the sentinel is not armed.
    pub viewer_mode: bool,
}

pub(crate) static STATE: OnceLock<State> = OnceLock::new();

/// Call first thing in `main()` (before logging/Bevy setup).
///
/// Installs the panic hook and arms the startup sentinel. Returns
/// `Some(report)` if the previous run crashed: show it instead of starting
/// the app, then call `report.acknowledge()` (the viewer's "Launch" button does).
pub fn init(config: Config) -> Option<CrashReport> {
    if STATE.get().is_some() {
        return None;
    }
    let dir = config
        .data_dir
        .clone()
        .or_else(|| platform::default_data_dir(&config.app_name))
        .unwrap_or_else(|| std::env::temp_dir().join(&config.app_name))
        .join("crashview");
    let _ = fs::create_dir_all(&dir);
    logbuf::set_capacity(config.log_lines);
    if config.full_backtraces {
        // Respect values the user already set. Safe fn in edition 2021; we run
        // at the very top of main(), before Bevy spawns its threads.
        for key in ["RUST_BACKTRACE", "BEVY_BACKTRACE"] {
            if std::env::var_os(key).is_none() {
                std::env::set_var(key, "full");
            }
        }
    }

    let pending = detect_pending(&dir, &config);
    let viewer_mode = pending.is_some();

    let state = State {
        dir: dir.clone(),
        mirror: platform::mirror_dir(),
        app_name: config.app_name.clone(),
        app_version: config.app_version.clone(),
        extra: config.extra.clone(),
        sentinel: config.sentinel,
        keep: config.keep_archived,
        full_backtraces: config.full_backtraces,
        viewer_mode,
    };
    if STATE.set(state).is_err() {
        return pending;
    }
    install_hook();
    if !viewer_mode && config.sentinel != SentinelMode::Off {
        let body = format!(
            "started: {}\npid: {}\nversion: {}\nmode: {:?}\n",
            report::iso8601_utc(report::unix_now()),
            std::process::id(),
            config.app_version,
            config.sentinel
        );
        let _ = fs::write(dir.join(SENTINEL), body);
    }
    pending
}

/// The app is up and running. In `Startup` mode this removes the sentinel.
pub fn mark_healthy() {
    if let Some(s) = STATE.get() {
        if s.sentinel == SentinelMode::Startup && !s.viewer_mode {
            let _ = fs::remove_file(s.dir.join(SENTINEL));
        }
    }
}

/// The app is exiting normally. Removes the sentinel in any mode.
pub fn mark_clean_exit() {
    if let Some(s) = STATE.get() {
        if !s.viewer_mode {
            let _ = fs::remove_file(s.dir.join(SENTINEL));
        }
    }
}

/// Directory holding `pending.txt` and `archive/` (after `init`).
pub fn report_dir() -> Option<PathBuf> {
    STATE.get().map(|s| s.dir.clone())
}

fn detect_pending(dir: &Path, cfg: &Config) -> Option<CrashReport> {
    let pending_path = dir.join(PENDING);
    let lock_path = dir.join(SENTINEL);

    if let Ok(text) = fs::read_to_string(&pending_path) {
        if !text.trim().is_empty() {
            let _ = fs::remove_file(&lock_path);
            return Some(CrashReport::new(text, pending_path));
        }
    }

    let prev = fs::read_to_string(&lock_path).ok()?;
    let _ = fs::remove_file(&lock_path);
    let mut text = report::header(&cfg.app_name, &cfg.app_version, &cfg.extra, "unclean exit");
    text.push_str(
        "The previous run never reached healthy/clean exit. It was either a native crash \
         (signal/abort/driver), a hang that got killed, or the OS killed it.\n\n",
    );
    report::section(&mut text, "previous run", &prev);
    if let Some(lc) = platform::logcat_tail(500) {
        report::section(
            &mut text,
            "logcat (last 500 lines; may include this launch)",
            &lc,
        );
    }
    let _ = report::write_atomic(&pending_path, &text);
    Some(CrashReport::new(text, pending_path))
}

fn install_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Never let reporting itself panic (that would abort without a report).
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write_panic_report(info)));
        prev(info);
    }));
}

fn write_panic_report(info: &std::panic::PanicHookInfo<'_>) {
    use std::fmt::Write as _;

    let Some(st) = STATE.get() else { return };
    if st.viewer_mode {
        return;
    }
    static WRITE_LOCK: Mutex<()> = Mutex::new(());
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "<non-string panic payload>".to_string()
    };
    let location = info
        .location()
        .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
        .unwrap_or_else(|| "<unknown>".to_string());
    let thread = std::thread::current();
    let thread_name = thread.name().unwrap_or("<unnamed>");

    let mut text = report::header(&st.app_name, &st.app_version, &st.extra, "panic");
    let _ = writeln!(text, "thread: {thread_name}");
    let _ = writeln!(text, "location: {location}");
    let _ = writeln!(text, "message: {payload}");
    text.push('\n');
    // force_capture ignores RUST_BACKTRACE. `{:#}` = every frame, unfiltered.
    let bt = std::backtrace::Backtrace::force_capture();
    let bt_text = if st.full_backtraces {
        format!("{bt:#}")
    } else {
        bt.to_string()
    };
    report::section(&mut text, "backtrace", &bt_text);
    report::section(&mut text, "recent log", &logbuf::snapshot());
    if let Some(lc) = platform::logcat_tail(300) {
        report::section(&mut text, "logcat (last 300 lines)", &lc);
    }

    let path = st.dir.join(PENDING);
    let full = match fs::read_to_string(&path) {
        Ok(prev) if !prev.trim().is_empty() => {
            if prev.len() > 400_000 {
                return;
            }
            format!("{prev}\n\n===== additional panic =====\n{text}")
        }
        _ => text,
    };
    let _ = report::write_atomic(&path, &full);
    if let Some(m) = &st.mirror {
        let _ = fs::write(m.join("crash.log"), &full);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("crashview-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn nothing_pending_on_clean_dir() {
        let d = tmp("clean");
        assert!(detect_pending(&d, &Config::new("t", "0")).is_none());
    }

    #[test]
    fn panic_file_is_pending_and_clears_lock() {
        let d = tmp("panic");
        fs::write(
            d.join(PENDING),
            "== crashview report ==\nkind: panic\nmessage: boom\n",
        )
        .unwrap();
        fs::write(d.join(SENTINEL), "x").unwrap();
        let r = detect_pending(&d, &Config::new("t", "0")).expect("pending");
        assert_eq!(r.kind(), CrashKind::Panic);
        assert_eq!(r.headline(), "panic: boom");
        assert!(!d.join(SENTINEL).exists());
    }

    #[test]
    fn stale_sentinel_becomes_unclean_exit_report() {
        let d = tmp("unclean");
        fs::write(d.join(SENTINEL), "started: now\n").unwrap();
        let r = detect_pending(&d, &Config::new("t", "0")).expect("pending");
        assert_eq!(r.kind(), CrashKind::UncleanExit);
        assert!(d.join(PENDING).exists());
        assert!(!d.join(SENTINEL).exists());
        assert!(r.text().contains("started: now"));
    }

    #[test]
    fn acknowledge_archives_the_report() {
        let d = tmp("ack");
        fs::write(d.join(SENTINEL), "x").unwrap();
        let r = detect_pending(&d, &Config::new("t", "0")).unwrap();
        r.acknowledge().unwrap();
        assert!(!d.join(PENDING).exists());
        assert_eq!(fs::read_dir(d.join(ARCHIVE)).unwrap().count(), 1);
        assert!(detect_pending(&d, &Config::new("t", "0")).is_none());
    }
}
