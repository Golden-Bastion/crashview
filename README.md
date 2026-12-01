# crashview

Crash capture plus a next-launch crash screen. Built for a Bevy game on Android
(no desktop, no adb needed), works on desktop too. The core has no Bevy
dependency; the Bevy screen is an optional feature.

## How it works

1. **Capture (while dying).** `init()` installs a panic hook that writes
   `pending.txt`: message, location, thread, full backtrace, the last N log
   lines, and on Android the app's own `logcat` tail. On Android a copy also
   goes to `Android/data/<package>/files/crash.log` (browsable with a file
   manager).
2. **Native crashes** (driver segfault, abort) skip the panic hook. A sentinel
   file `running.lock` covers them: created in `init()`, deleted by
   `mark_healthy()`. If it is still there next launch, the last run died
   before it got going, and a report is built from logcat.
3. **Display (next launch).** `init()` returns `Some(report)` when a crash is
   pending. You show it instead of starting the game. "Launch game" archives
   the report and relaunches the process, so the game then starts normally.
   Nothing is ever lost: reports go to `archive/` (last 10 kept).

## Wiring (Bevy game)

`Cargo.toml` of your game:

```toml
[dependencies]
crashview = { version = "0.1", features = ["viewer", "tracing"] }
# on desktop, for a working Copy button:
# crashview = { version = "0.1", features = ["viewer", "tracing", "desktop-clipboard"] }
bevy = { version = "0.20", features = [ /* what you have, plus: */ "bevy_ui", "bevy_text", "default_font", "backtrace" ] }

[profile.release]
debug = "line-tables-only"   # readable backtraces
strip = "none"
```

`main.rs`:

```rust
use bevy::log::LogPlugin;
use bevy::prelude::*;

fn main() {
    let cfg = crashview::Config::new("my-game", env!("CARGO_PKG_VERSION"));
    if let Some(report) = crashview::init(cfg) {
        crashview::viewer::run(report);
        return;
    }

    App::new()
        .add_plugins(DefaultPlugins.set(LogPlugin {
            custom_layer: |_| Some(Box::new(crashview::log_layer())),
            ..default()
        }))
        .add_plugins(crashview::viewer::CrashviewHealthyPlugin::default()) // healthy after 120 frames
        .run();
}
```

On Android your entry point is the usual `#[bevy_main]` / `android_main`; put the
same code in it. `init()` must run before Bevy builds the app.

## Without Bevy

Skip the `viewer` feature. `init()`, `mark_healthy()`, `log_line()`,
`CrashReport::{text, copy_to_clipboard, share, acknowledge}` and
`restart_app()` are plain functions; draw the screen with whatever you have.
`cargo run --example std_only -- panic` demos the whole flow on desktop.

## Backtraces

- `init()` sets `RUST_BACKTRACE=full` and `BEVY_BACKTRACE=full` unless you
  already set them (turn off with `.full_backtraces(false)`). It must be the
  first thing in `main()`: std reads the env var once and caches it.
- Bevy's own error backtrace (errors returned from systems) only exists if
  Bevy's `backtrace` cargo feature is on; the env vars alone do nothing there.
- The report's own backtrace is captured with `force_capture()`, so it never
  depends on the env vars. With `full_backtraces` it is the unfiltered format.
- Cost: with the Bevy `backtrace` feature + `RUST_BACKTRACE` set, every
  `BevyError` captures a backtrace when created. Fine for debugging, but
  measure if your systems return errors every frame.

## Sentinel modes

| Mode | Reports | Caveat |
|---|---|---|
| `Startup` (default) | died/hung before `mark_healthy()` | does not see crashes after healthy |
| `Session` | died before `mark_clean_exit()` | Android kills background apps, so false alarms |
| `Off` | Rust panics only | |

## Things to know

- A panic that something catches and survives is still recorded, so you may be
  shown a report for a run that kept going. Usually still worth reading.
- Viewer mode does not arm the sentinel and does not overwrite the pending
  report if the viewer itself panics.
- Android Copy/Share payloads are cut to ~200 KB (Binder limit). Full text is
  always in `pending.txt` / `archive/`.
- bevy_ui has no text selection, hence Copy and Share (share sheet: send the
  trace to a messenger, notes, mail).
- Linux desktop: clipboard content dies with the process, so Copy then
  "Launch game" loses it. Paste first, or use Quit.
- Release builds need symbols for useful backtraces (see profile above).

