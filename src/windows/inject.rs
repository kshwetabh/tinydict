//! Put text into the focused window. Two ways (`insert` in the config):
//!
//! - `paste` (default): place the text on the clipboard, send Ctrl+V, then put
//!   the previous clipboard text back. The text arrives at once and in order.
//! - `type`: `SendInput` Unicode keystrokes, like `xdotool type` on X11. It
//!   leaves the clipboard alone and works where Ctrl+V does not paste, but
//!   some applications (Windows 11 Notepad) scramble fast synthetic typing.
//!
//! Windows does not deliver synthetic input to windows of a higher integrity
//! level: an elevated (administrator) window receives nothing unless tinydict
//! is elevated too.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT,
};

use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};

use crate::config::Insert;
use crate::winutil::wide;

const CF_UNICODETEXT: u32 = 13;
const VK_V: u16 = 0x56;
/// How long the application gets to read the clipboard before the previous text goes back.
const PASTE_SETTLE: Duration = Duration::from_millis(400);

/// Put `text` into the focused window; returns what was done, for the log.
pub fn insert(text: &str, mode: Insert, delay_ms: u32) -> Result<&'static str, String> {
    clear_modifiers()?;
    if mode == Insert::Paste {
        // Only text can be put back afterwards, so a copied image or file list is not replaced.
        if unsafe { CountClipboardFormats() == 0 || IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 } {
            return paste(text).map(|()| "pasted");
        }
        crate::log!("the clipboard holds something other than text; typing instead of pasting");
    }
    type_text(text, delay_ms).map(|()| "typed")
}

fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

fn send(inputs: &[INPUT]) -> Result<(), String> {
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err(format!("SendInput delivered {sent} of {} events (error {})", inputs.len(), unsafe { GetLastError() }));
    }
    Ok(())
}

/// Held modifiers would turn the input into other shortcuts: wait for the
/// hotkey's modifiers to be let go, then release whatever is still down.
fn clear_modifiers() -> Result<(), String> {
    const MODIFIERS: [u16; 5] = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];
    let down = |vk: u16| unsafe { GetAsyncKeyState(vk as i32) } < 0;
    let deadline = Instant::now() + Duration::from_millis(1500);
    while MODIFIERS.iter().any(|&vk| down(vk)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let ups: Vec<INPUT> = MODIFIERS.iter().filter(|&&vk| down(vk)).map(|&vk| key(vk, 0, KEYEVENTF_KEYUP)).collect();
    if ups.is_empty() { Ok(()) } else { send(&ups) }
}

fn type_text(text: &str, delay_ms: u32) -> Result<(), String> {
    let delay = Duration::from_millis(delay_ms as u64);
    let mut units = [0u16; 2];
    let mut inputs: Vec<INPUT> = Vec::with_capacity(4);
    for ch in text.chars() {
        inputs.clear();
        match ch {
            '\r' => continue,
            // a real Enter key press, as xdotool types it
            '\n' => inputs.extend([key(VK_RETURN, 0, 0), key(VK_RETURN, 0, KEYEVENTF_KEYUP)]),
            _ => {
                for &unit in ch.encode_utf16(&mut units).iter() {
                    inputs.extend([key(0, unit, KEYEVENTF_UNICODE), key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]);
                }
            }
        }
        send(&inputs)?;
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    Ok(())
}

/// The open clipboard; closed again on drop.
struct Clipboard {
    owner: HWND,
}

impl Clipboard {
    fn open() -> Result<Clipboard, String> {
        // The clipboard is opened for a window of this thread. With no window, OpenClipboard
        // reports success while another program still has the clipboard open (also without a
        // window), and every call after that fails.
        let owner = unsafe { CreateWindowExW(0, wide("STATIC").as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) };
        if owner.is_null() {
            return Err("cannot create a window to open the clipboard".into());
        }
        // another program (clipboard history, a clipboard manager) may hold the clipboard for a moment
        for _ in 0..50 {
            if unsafe { OpenClipboard(owner) } != 0 {
                return Ok(Clipboard { owner });
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        unsafe { DestroyWindow(owner) };
        Err("the clipboard is in use by another program".into())
    }

    /// The clipboard's text, if it holds any.
    fn text(&self) -> Option<Vec<u16>> {
        // SAFETY: the handle belongs to the clipboard and stays valid while it is open;
        // at most GlobalSize bytes are read.
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                return None;
            }
            let data = GlobalLock(handle) as *const u16;
            if data.is_null() {
                return None;
            }
            let max = GlobalSize(handle) / 2;
            let mut len = 0;
            while len < max && *data.add(len) != 0 {
                len += 1;
            }
            let text = std::slice::from_raw_parts(data, len).to_vec();
            GlobalUnlock(handle);
            Some(text)
        }
    }

    /// Replace the clipboard contents with `text`, marked so that the clipboard
    /// history (Win+V) and cloud clipboard do not record it.
    fn set_text(&self, text: &[u16]) -> Result<(), String> {
        // SAFETY: each block is allocated with room for what is written; the
        // clipboard owns a block once SetClipboardData has accepted it.
        unsafe {
            EmptyClipboard();
            let block = GlobalAlloc(GMEM_MOVEABLE, (text.len() + 1) * 2);
            let data = if block.is_null() { std::ptr::null_mut() } else { GlobalLock(block) as *mut u16 };
            if data.is_null() {
                return Err("out of memory for the clipboard text".into());
            }
            std::ptr::copy_nonoverlapping(text.as_ptr(), data, text.len());
            *data.add(text.len()) = 0;
            GlobalUnlock(block);
            if SetClipboardData(CF_UNICODETEXT, block).is_null() {
                GlobalFree(block);
                return Err(format!("cannot set the clipboard (error {})", GetLastError()));
            }
            let exclude = RegisterClipboardFormatW(wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr());
            let marker = GlobalAlloc(GMEM_MOVEABLE, 1);
            if exclude != 0 && !marker.is_null() && SetClipboardData(exclude, marker).is_null() {
                GlobalFree(marker);
            }
        }
        Ok(())
    }
}

fn paste(text: &str) -> Result<(), String> {
    // clipboard text uses CR LF line ends
    let units: Vec<u16> = text.replace('\r', "").replace('\n', "\r\n").encode_utf16().collect();
    let previous = {
        let clipboard = Clipboard::open()?;
        let previous = clipboard.text();
        clipboard.set_text(&units)?;
        previous
    };
    let ours = unsafe { GetClipboardSequenceNumber() };
    send(&[key(VK_CONTROL, 0, 0), key(VK_V, 0, 0), key(VK_V, 0, KEYEVENTF_KEYUP), key(VK_CONTROL, 0, KEYEVENTF_KEYUP)])?;
    std::thread::sleep(PASTE_SETTLE);
    // Put the previous text back, unless something else was copied in the meantime.
    if unsafe { GetClipboardSequenceNumber() } == ours {
        let clipboard = Clipboard::open()?;
        match previous {
            Some(text) => clipboard.set_text(&text)?,
            None => unsafe {
                EmptyClipboard();
            },
        }
    }
    Ok(())
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // what was placed on the clipboard stays there after its window is gone
        unsafe {
            CloseClipboard();
            DestroyWindow(self.owner);
        }
    }
}
