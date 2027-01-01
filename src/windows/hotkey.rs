//! Global hotkey on Windows via `RegisterHotKey` (Ctrl+Alt+Space by default).
//! `MOD_NOREPEAT` gives one press per hold; Windows reports no key-up for a
//! hotkey, so the release (needed for push-to-talk) is found by polling the key.

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, GetLastError};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

use crate::config::{Hotkey, Key};
use crate::msg::Msg;

/// A second press this soon after the previous one is a key bounce, not a request to stop.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// The virtual-key code of the hotkey's key.
fn virtual_key(key: Key) -> u32 {
    match key {
        Key::Space => 0x20,
        Key::Char(c) => c as u32,
        Key::F(n) => 0x70 + (n as u32 - 1),
    }
}

/// Spawn the listener thread; sends HotkeyPressed / HotkeyReleased / HotkeyError.
pub fn spawn(tx: Sender<Msg>, hotkey: Hotkey) {
    std::thread::spawn(move || {
        if let Err(e) = run(tx.clone(), hotkey) {
            let _ = tx.send(Msg::HotkeyError(e));
        }
    });
}

fn run(tx: Sender<Msg>, hotkey: Hotkey) -> Result<(), String> {
    let label = hotkey.label();
    let vk = virtual_key(hotkey.key);
    let mut mods = MOD_NOREPEAT;
    for (on, flag) in [(hotkey.ctrl, MOD_CONTROL), (hotkey.alt, MOD_ALT), (hotkey.shift, MOD_SHIFT), (hotkey.sup, MOD_WIN)] {
        if on {
            mods |= flag;
        }
    }
    // A thread-level hotkey (no window): WM_HOTKEY arrives in this thread's message queue.
    if unsafe { RegisterHotKey(std::ptr::null_mut(), 1, mods, vk) } == 0 {
        let err = unsafe { GetLastError() };
        return Err(if err == ERROR_HOTKEY_ALREADY_REGISTERED {
            format!("{label} is already registered by another program")
        } else {
            format!("cannot register {label} (error {err})")
        });
    }
    crate::log!("hotkey: registered {label}");

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    let mut last_press: Option<Instant> = None;
    loop {
        if unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } <= 0 {
            return Err("hotkey message loop ended".into());
        }
        if msg.message != WM_HOTKEY {
            continue;
        }
        if last_press.is_some_and(|t| t.elapsed() < DEBOUNCE) {
            crate::log!("hotkey: ignored a repeated press");
            continue;
        }
        last_press = Some(Instant::now());
        let _ = tx.send(Msg::HotkeyPressed);
        while unsafe { GetAsyncKeyState(vk as i32) } < 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = tx.send(Msg::HotkeyReleased);
    }
}
