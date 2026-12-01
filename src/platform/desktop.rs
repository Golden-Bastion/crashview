use std::path::PathBuf;

/// Per-user data dir for `app` without extra crates.
pub fn default_data_dir(app: &str) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base =
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    base.map(|b| b.join(app))
}

/// Android only (app-specific external dir you can browse without root).
pub fn mirror_dir() -> Option<PathBuf> {
    None
}

/// Android only.
pub fn logcat_tail(_lines: usize) -> Option<String> {
    None
}

#[cfg(feature = "desktop-clipboard")]
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    use std::cell::RefCell;
    thread_local! {
        // Kept alive: on Linux/X11 the clipboard content dies with the handle.
        static CLIP: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
    }
    CLIP.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            *c = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
        }
        c.as_mut()
            .unwrap()
            .set_text(text.to_owned())
            .map_err(|e| e.to_string())
    })
}

#[cfg(not(feature = "desktop-clipboard"))]
pub fn copy_to_clipboard(_text: &str) -> Result<(), String> {
    Err("built without the `desktop-clipboard` feature; the report is on disk".to_string())
}

/// Desktop has no share sheet; copy instead.
pub fn share_text(_subject: &str, text: &str) -> Result<(), String> {
    copy_to_clipboard(text)
}

/// Spawn a fresh copy of this executable and exit.
pub fn restart_app() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .spawn()
        .map_err(|e| e.to_string())?;
    std::process::exit(0)
}
