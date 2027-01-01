//! Type text into the focused window with `xdotool type` (XTest synthetic
//! keystrokes). This works in every X11 client, including terminals, unlike
//! clipboard-paste shortcuts. Text is piped over stdin (`--file -`) so leading
//! dashes and special characters never reach xdotool's argument parser.

use std::io::Write;
use std::process::{Command, Stdio};

use crate::config::Insert;

/// Put `text` into the focused window; returns what was done, for the log.
/// Only typing exists on X11 (the config rejects `insert = "paste"` here).
pub fn insert(text: &str, _mode: Insert, delay_ms: u32) -> Result<&'static str, String> {
    type_text(text, delay_ms).map(|()| "typed")
}

fn type_text(text: &str, delay_ms: u32) -> Result<(), String> {
    let delay = delay_ms.to_string();
    let mut child = Command::new("xdotool")
        .args(["type", "--clearmodifiers", "--delay", &delay, "--file", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run xdotool: {e}"))?;
    {
        let stdin = child.stdin.as_mut().ok_or("xdotool: no stdin pipe")?;
        stdin.write_all(text.as_bytes()).map_err(|e| format!("xdotool stdin: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("xdotool: {e}"))?;
    if !out.status.success() {
        return Err(format!("xdotool type failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}
