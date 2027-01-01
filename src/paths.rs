//! Where tinydict keeps its files on each platform.
//!
//! Linux (XDG):  config `~/.config/tinydict/config.toml`, models `~/.local/share/tinyasr/models`,
//!               log `~/.local/state/tinydict/daemon.log`.
//! Windows:      config `%APPDATA%\tinydict\config.toml`, models `%LOCALAPPDATA%\tinyasr\models`,
//!               log `%LOCALAPPDATA%\tinydict\daemon.log`.

use std::path::PathBuf;

/// The script that downloads the models, as shown in error messages.
#[cfg(not(windows))]
pub const GET_MODELS: &str = "scripts/get-models.sh";
#[cfg(windows)]
pub const GET_MODELS: &str = "scripts\\get-models.ps1";

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

pub fn expand_tilde(s: &str) -> PathBuf {
    let rest = s.strip_prefix("~/").or_else(|| if cfg!(windows) { s.strip_prefix("~\\") } else { None });
    if let Some(rest) = rest {
        if let Some(home) = home() {
            return home.join(rest);
        }
    }
    if s == "~" {
        if let Some(home) = home() {
            return home;
        }
    }
    PathBuf::from(s)
}

#[cfg(not(windows))]
pub fn config_file() -> PathBuf {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(x) if !x.is_empty() => PathBuf::from(x),
        _ => expand_tilde("~/.config"),
    };
    base.join("tinydict").join("config.toml")
}

#[cfg(not(windows))]
pub fn default_model_dir() -> PathBuf {
    expand_tilde("~/.local/share/tinyasr/models")
}

#[cfg(not(windows))]
pub fn state_dir() -> PathBuf {
    if let Some(x) = std::env::var_os("XDG_STATE_HOME").filter(|x| !x.is_empty()) {
        return PathBuf::from(x).join("tinydict");
    }
    home().unwrap_or_default().join(".local").join("state").join("tinydict")
}

/// A Windows known folder from its environment variable, else its usual place under the profile.
#[cfg(windows)]
fn known_folder(var: &str, under_profile: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(x) if !x.is_empty() => PathBuf::from(x),
        _ => home().unwrap_or_default().join(under_profile),
    }
}

#[cfg(windows)]
pub fn config_file() -> PathBuf {
    known_folder("APPDATA", "AppData\\Roaming").join("tinydict").join("config.toml")
}

#[cfg(windows)]
pub fn default_model_dir() -> PathBuf {
    known_folder("LOCALAPPDATA", "AppData\\Local").join("tinyasr").join("models")
}

#[cfg(windows)]
pub fn state_dir() -> PathBuf {
    known_folder("LOCALAPPDATA", "AppData\\Local").join("tinydict")
}
