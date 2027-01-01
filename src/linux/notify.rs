//! Desktop notifications through `notify-send` (xfce4-notifyd on this box).

use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

use crate::msg::Msg;

/// Nothing to set up: `notify-send` is run per notification.
pub fn init(_tx: Sender<Msg>, _hotkey: &str) {}

pub fn shutdown() {}

/// A progress notification (ready / listening / transcribing).
pub fn status(enabled: bool, summary: &str, body: &str) {
    send(enabled, summary, body, false);
}

pub fn send(enabled: bool, summary: &str, body: &str, urgent: bool) {
    if !enabled {
        return;
    }
    let mut cmd = Command::new("notify-send");
    cmd.args(["-a", "tinydict", "-t", if urgent { "3500" } else { "1500" }]);
    if urgent {
        cmd.args(["-u", "critical"]);
    }
    cmd.arg(summary);
    if !body.is_empty() {
        cmd.arg(body);
    }
    let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}
