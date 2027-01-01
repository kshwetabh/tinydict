//! Single-instance named pipe `\\.\pipe\tinydict-<user>`, the Windows stand-in
//! for the Unix socket. Commands: `toggle`, `quit`. Used by the CLI.
//! The default pipe security lets only this user (and administrators) write to it.

use std::io::{Read, Write};
use std::sync::mpsc::Sender;
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};

use crate::msg::Msg;
use crate::winutil::wide;

pub fn pipe_name() -> String {
    let user: String = std::env::var("USERNAME")
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    format!(r"\\.\pipe\tinydict-{user}")
}

/// One line from the connected client (at most 64 bytes).
fn read_line(pipe: HANDLE) -> String {
    let mut line = Vec::new();
    let mut byte = 0u8;
    let mut got = 0u32;
    while line.len() < 64 && unsafe { ReadFile(pipe, &mut byte, 1, &mut got, std::ptr::null_mut()) } != 0 && got == 1 && byte != b'\n' {
        line.push(byte);
    }
    String::from_utf8_lossy(&line).trim().to_string()
}

/// Create the pipe and start the listener thread. Refuses to start if another
/// daemon already owns the pipe.
pub fn spawn_server(tx: Sender<Msg>) -> Result<(), String> {
    let name = pipe_name();
    let wname = wide(&name);
    let pipe = unsafe {
        CreateNamedPipeW(
            wname.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            256,
            256,
            0,
            std::ptr::null(),
        )
    };
    if pipe == INVALID_HANDLE_VALUE {
        let err = unsafe { GetLastError() };
        return Err(if err == ERROR_ACCESS_DENIED || err == ERROR_PIPE_BUSY {
            format!("another tinydict daemon is already running ({name})")
        } else {
            format!("cannot create {name} (error {err})")
        });
    }
    let pipe = pipe as usize;
    std::thread::spawn(move || {
        let pipe = pipe as HANDLE;
        loop {
            let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED };
            if !connected {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            let (msg, reply) = match read_line(pipe).as_str() {
                "toggle" => (Some(Msg::Toggle), "ok\n"),
                "quit" => (Some(Msg::Quit), "ok\n"),
                _ => (None, "usage: toggle | quit\n"),
            };
            unsafe {
                let mut written = 0u32;
                WriteFile(pipe, reply.as_ptr(), reply.len() as u32, &mut written, std::ptr::null_mut());
                // wait until the client has read the reply, then hang up
                FlushFileBuffers(pipe);
                DisconnectNamedPipe(pipe);
            }
            if let Some(m) = msg {
                let _ = tx.send(m);
            }
        }
    });
    Ok(())
}

/// Nothing to remove: the pipe disappears with the process.
pub fn cleanup() {}

pub fn send_command(cmd: &str) -> Result<String, String> {
    let name = pipe_name();
    let mut tries = 0;
    let mut pipe = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(&name) {
            Ok(f) => break f,
            // the daemon is answering another client
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && tries < 40 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("tinydict daemon not running? ({name}: {e})")),
        }
    };
    writeln!(pipe, "{cmd}").map_err(|e| format!("send failed: {e}"))?;
    let mut resp = String::new();
    let _ = pipe.read_to_string(&mut resp);
    Ok(resp.trim().to_string())
}
