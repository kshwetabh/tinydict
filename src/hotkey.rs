//! Global Ctrl+Space grab on X11 via the pure-Rust x11rb protocol client.
//! XKB detectable auto-repeat is enabled so holding the keys does not produce
//! repeated press/release pairs (the daemon gets one press and one release).

use std::sync::mpsc::Sender;

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xkb::{self, ConnectionExt as XkbExt, PerClientFlag};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;

use crate::msg::Msg;

const KEYSYM_SPACE: u32 = 0x20;

/// Spawn the X11 listener thread; sends HotkeyPressed / HotkeyReleased / HotkeyError.
pub fn spawn(tx: Sender<Msg>) {
    std::thread::spawn(move || {
        if let Err(e) = run(tx.clone()) {
            let _ = tx.send(Msg::HotkeyError(e));
        }
    });
}

fn run(tx: Sender<Msg>) -> Result<(), String> {
    let (conn, screen_num) = RustConnection::connect(None).map_err(|e| format!("cannot connect to X11: {e}"))?;
    let root = conn.setup().roots[screen_num].root;

    // Find the keycode currently mapped to the space keysym.
    let min = conn.setup().min_keycode;
    let max = conn.setup().max_keycode;
    let map = conn
        .get_keyboard_mapping(min, max - min + 1)
        .map_err(|e| format!("get_keyboard_mapping: {e}"))?
        .reply()
        .map_err(|e| format!("get_keyboard_mapping: {e}"))?;
    let per = map.keysyms_per_keycode.max(1) as usize;
    let mut keycode: Option<u8> = None;
    for (i, syms) in map.keysyms.chunks(per).enumerate() {
        if syms.contains(&KEYSYM_SPACE) {
            keycode = Some(min + i as u8);
            break;
        }
    }
    let kc = keycode.ok_or("cannot find the space key in the X11 keymap")?;

    // Detectable auto-repeat: holding Ctrl+Space yields KeyPress repeats only,
    // never a Release/Press pair, so key-down/up tracking stays clean.
    if let Ok(cookie) = conn.xkb_use_extension(1, 0) {
        if let Ok(rep) = cookie.reply() {
            if rep.supported {
                if let Ok(fl) = conn.xkb_per_client_flags(
                    u16::from(xkb::ID::USE_CORE_KBD),
                    PerClientFlag::DETECTABLE_AUTO_REPEAT,
                    PerClientFlag::DETECTABLE_AUTO_REPEAT,
                    0u32.into(),
                    0u32.into(),
                    0u32.into(),
                ) {
                    let _ = fl.reply();
                }
            }
        }
    }

    // Grab Ctrl+Space regardless of CapsLock / NumLock state.
    let ctrl = u16::from(KeyButMask::CONTROL);
    let lock = u16::from(KeyButMask::LOCK);
    let mod2 = u16::from(KeyButMask::MOD2);
    for extra in [0u16, lock, mod2, lock | mod2] {
        let cookie = conn
            .grab_key(false, root, ModMask::from(ctrl | extra), kc, GrabMode::ASYNC, GrabMode::ASYNC)
            .map_err(|e| format!("grab_key: {e}"))?;
        cookie
            .check()
            .map_err(|e| format!("Ctrl+Space is already grabbed by another program (X error {e})"))?;
    }
    conn.flush().map_err(|e| format!("X11 flush: {e}"))?;
    crate::log!("X11: grabbed Ctrl+Space (keycode {kc})");

    let mut down = false;
    loop {
        match conn.wait_for_event() {
            Ok(Event::KeyPress(ev)) if ev.detail == kc => {
                if !down {
                    down = true;
                    let _ = tx.send(Msg::HotkeyPressed);
                }
            }
            Ok(Event::KeyRelease(ev)) if ev.detail == kc => {
                if down {
                    down = false;
                    let _ = tx.send(Msg::HotkeyReleased);
                }
            }
            Ok(_) => {}
            Err(e) => {
                return Err(format!("X11 connection lost: {e}"));
            }
        }
    }
}
