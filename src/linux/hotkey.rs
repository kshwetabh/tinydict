//! Global hotkey grab (Ctrl+Space by default) on X11 via the pure-Rust x11rb protocol client.
//! XKB detectable auto-repeat is enabled so holding the keys does not produce
//! repeated press/release pairs (the daemon gets one press and one release).

use std::sync::mpsc::Sender;

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xkb::{self, ConnectionExt as XkbExt, PerClientFlag};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;

use crate::config::{Hotkey, Key};
use crate::msg::Msg;

/// The X11 keysym of the hotkey's key (letters as their lowercase keysym).
fn keysym(key: Key) -> u32 {
    match key {
        Key::Space => 0x20,
        Key::Char(c) => c.to_ascii_lowercase() as u32,
        Key::F(n) => 0xffbe + (n as u32 - 1),
    }
}

/// Spawn the X11 listener thread; sends HotkeyPressed / HotkeyReleased / HotkeyError.
pub fn spawn(tx: Sender<Msg>, hotkey: Hotkey) {
    std::thread::spawn(move || {
        if let Err(e) = run(tx.clone(), hotkey) {
            let _ = tx.send(Msg::HotkeyError(e));
        }
    });
}

fn run(tx: Sender<Msg>, hotkey: Hotkey) -> Result<(), String> {
    let label = hotkey.label();
    let keysym = keysym(hotkey.key);
    let (conn, screen_num) = RustConnection::connect(None).map_err(|e| format!("cannot connect to X11: {e}"))?;
    let root = conn.setup().roots[screen_num].root;

    // Find the keycode currently mapped to the hotkey's keysym.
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
        if syms.contains(&keysym) {
            keycode = Some(min + i as u8);
            break;
        }
    }
    let kc = keycode.ok_or_else(|| format!("cannot find the key of {label} in the X11 keymap"))?;

    // Detectable auto-repeat: holding the hotkey yields KeyPress repeats only,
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

    // Grab the hotkey regardless of CapsLock / NumLock state.
    let mut mods = 0u16;
    for (on, mask) in [(hotkey.ctrl, KeyButMask::CONTROL), (hotkey.alt, KeyButMask::MOD1), (hotkey.shift, KeyButMask::SHIFT), (hotkey.sup, KeyButMask::MOD4)] {
        if on {
            mods |= u16::from(mask);
        }
    }
    let lock = u16::from(KeyButMask::LOCK);
    let mod2 = u16::from(KeyButMask::MOD2);
    for extra in [0u16, lock, mod2, lock | mod2] {
        let cookie = conn
            .grab_key(false, root, ModMask::from(mods | extra), kc, GrabMode::ASYNC, GrabMode::ASYNC)
            .map_err(|e| format!("grab_key: {e}"))?;
        cookie
            .check()
            .map_err(|e| format!("{label} is already grabbed by another program (X error {e})"))?;
    }
    conn.flush().map_err(|e| format!("X11 flush: {e}"))?;
    crate::log!("X11: grabbed {label} (keycode {kc})");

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
