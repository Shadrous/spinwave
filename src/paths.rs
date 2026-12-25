//! Per-user base folders: XDG on Linux (`~/.config`, `~/.cache`), `%APPDATA%`
//! (settings) and `%LOCALAPPDATA%` (cache) on Windows, and the user Library
//! on macOS. Callers add `spinwave`.

use std::path::PathBuf;

fn base(xdg_var: &str, home_sub: &str, windows_var: &str) -> Option<PathBuf> {
    std::env::var_os(xdg_var)
        .or_else(|| if cfg!(windows) { std::env::var_os(windows_var) } else { None })
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(home_sub)))
}

#[cfg(not(test))]
pub fn config_home() -> Option<PathBuf> {
    let home_sub = if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" };
    base("XDG_CONFIG_HOME", home_sub, "APPDATA")
}

pub fn cache_home() -> Option<PathBuf> {
    let home_sub = if cfg!(target_os = "macos") { "Library/Caches" } else { ".cache" };
    base("XDG_CACHE_HOME", home_sub, "LOCALAPPDATA")
}
