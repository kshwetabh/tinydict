//! Single-instance Unix socket at `$XDG_RUNTIME_DIR/tinydict.sock`.
//! Commands: `toggle`, `quit`. Used by the CLI and as an XFCE shortcut fallback.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Duration;

use crate::msg::Msg;

pub fn socket_path() -> PathBuf {
    if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR").filter(|x| !x.is_empty()) {
        return PathBuf::from(d).join("tinydict.sock");
    }
    PathBuf::from(format!("/tmp/tinydict-{}.sock", unsafe { libc::geteuid() }))
}

/// Bind the socket and start the listener thread. Refuses to start if another
/// daemon is already answering on the socket; removes a stale socket file.
pub fn spawn_server(tx: Sender<Msg>) -> Result<(), String> {
    let path = socket_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if path.exists() {
        match UnixStream::connect(&path) {
            Ok(_) => return Err(format!("another tinydict daemon is already running ({})", path.display())),
            Err(_) => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    let listener = UnixListener::bind(&path).map_err(|e| format!("cannot bind {}: {e}", path.display()))?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let Ok(mut reader) = s.try_clone().map(|c| BufReader::new(c)) else { continue };
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let msg = match line.trim() {
                "toggle" => Some((Msg::Toggle, "ok\n")),
                "quit" => Some((Msg::Quit, "ok\n")),
                _ => None,
            };
            match msg {
                Some((m, reply)) => {
                    let _ = s.write_all(reply.as_bytes());
                    let _ = tx.send(m);
                }
                None => {
                    let _ = s.write_all(b"usage: toggle | quit\n");
                }
            }
        }
    });
    Ok(())
}

pub fn cleanup() {
    let _ = std::fs::remove_file(socket_path());
}

pub fn send_command(cmd: &str) -> Result<String, String> {
    let path = socket_path();
    let mut stream = UnixStream::connect(&path).map_err(|e| format!("tinydict daemon not running? ({}: {e})", path.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(2))).ok();
    writeln!(stream, "{cmd}").map_err(|e| format!("send failed: {e}"))?;
    stream.flush().ok();
    let mut resp = String::new();
    let _ = std::io::Read::read_to_string(&mut stream, &mut resp);
    Ok(resp.trim().to_string())
}
