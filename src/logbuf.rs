//! Ring buffer of recent log lines, included in every crash report.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static CAP: AtomicUsize = AtomicUsize::new(300);
static BUF: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static START: OnceLock<Instant> = OnceLock::new();

pub(crate) fn set_capacity(n: usize) {
    CAP.store(n.max(1), Ordering::Relaxed);
    START.get_or_init(Instant::now);
}

/// Push one line into the ring buffer manually (for apps not using `tracing`).
pub fn log_line(line: impl AsRef<str>) {
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f32();
    let mut l = format!("[{t:9.3}] {}", line.as_ref());
    if l.len() > 500 {
        let mut end = 500;
        while !l.is_char_boundary(end) {
            end -= 1;
        }
        l.truncate(end);
        l.push_str("...");
    }
    let cap = CAP.load(Ordering::Relaxed);
    let mut b = match BUF.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    while b.len() >= cap {
        b.pop_front();
    }
    b.push_back(l);
}

/// Used from the panic hook, so it never blocks.
pub(crate) fn snapshot() -> String {
    let b = match BUF.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(_) => return "(log buffer busy)".to_string(),
    };
    let mut s = String::new();
    for l in b.iter() {
        s.push_str(l);
        s.push('\n');
    }
    if s.is_empty() {
        s.push_str("(empty)");
    }
    s
}

#[cfg(feature = "tracing")]
mod layer {
    use super::log_line;
    use std::fmt::Write as _;
    use tracing_subscriber::layer::Context;
    use tracing_subscriber::Layer;

    /// Tracing layer feeding the crash report's "recent log" section (INFO and above).
    #[derive(Default, Clone, Copy)]
    pub struct RingLayer;

    #[derive(Default)]
    struct Visitor(String);

    impl tracing::field::Visit for Visitor {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                let _ = write!(self.0, "{value:?}");
            } else {
                let _ = write!(self.0, " {}={:?}", field.name(), value);
            }
        }
    }

    impl<S: tracing::Subscriber> Layer<S> for RingLayer {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            let meta = event.metadata();
            if *meta.level() > tracing::Level::INFO {
                return;
            }
            let mut v = Visitor::default();
            event.record(&mut v);
            log_line(format!("{:<5} {}: {}", meta.level(), meta.target(), v.0));
        }
    }

    pub fn log_layer() -> RingLayer {
        RingLayer
    }
}

#[cfg(feature = "tracing")]
pub use layer::{log_layer, RingLayer};
