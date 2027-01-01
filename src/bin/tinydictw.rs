//! Windows launcher for the background daemon: starts `tinydict.exe daemon`
//! from the same folder without a console window, then exits. Used by the
//! autostart entry; `tinydict.exe` itself stays a console program so the CLI
//! commands can print. On other systems run `tinydict daemon` directly.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        args.push("daemon".into());
    }
    let started = std::env::current_exe().and_then(|me| {
        Command::new(me.with_file_name("tinydict.exe"))
            .args(&args)
            // tells the daemon to report a failed start in a message box
            .env("TINYDICT_NO_CONSOLE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    });
    if let Err(e) = started {
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let text = wide(&format!("Cannot start tinydict.exe: {e}"));
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), wide("tinydict").as_ptr(), MB_OK | MB_ICONERROR) };
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("tinydictw is only needed on Windows; run `tinydict daemon` instead");
    std::process::exit(2);
}
