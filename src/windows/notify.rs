//! Windows notifications through a notification-area (tray) icon. Errors and
//! "heard nothing" show as balloon notifications; progress (ready, listening,
//! transcribing) is left to the HUD. Right- or left-click the icon to quit.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, HICON, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MSG, MessageBoxW, PostMessageW, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    WM_APP, WM_CONTEXTMENU, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};

use crate::msg::Msg;
use crate::winutil::{copy_wide, wide};

/// Callback message the shell posts for mouse events on the icon.
const WM_TRAY: u32 = WM_APP + 1;
const TRAY_ID: u32 = 1;
const MENU_QUIT: usize = 1;

static WINDOW: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
static ICON: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
/// The shell's "TaskbarCreated" message: Explorer restarted and lost the icon.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static TX: OnceLock<Sender<Msg>> = OnceLock::new();
static TIP: OnceLock<String> = OnceLock::new();

/// Start the tray icon thread. `hotkey` is shown in the tooltip and the menu.
pub fn init(tx: Sender<Msg>, hotkey: &str) {
    let _ = TX.set(tx);
    let _ = TIP.set(format!("tinydict - {hotkey} to dictate"));
    let (ready_tx, ready_rx) = channel::<()>();
    std::thread::spawn(move || {
        if let Err(e) = run(ready_tx) {
            crate::log!("tray icon unavailable: {e}");
        }
    });
    // so the first notification already finds the icon
    let _ = ready_rx.recv_timeout(Duration::from_secs(2));
}

/// Remove the icon; Windows would otherwise leave it until the mouse moves over it.
pub fn shutdown() {
    let hwnd = WINDOW.swap(std::ptr::null_mut(), Ordering::SeqCst);
    if !hwnd.is_null() {
        unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd)) };
    }
}

/// A progress notification (ready / listening / transcribing): the HUD shows these.
pub fn status(_enabled: bool, _summary: &str, _body: &str) {}

pub fn send(enabled: bool, summary: &str, body: &str, urgent: bool) {
    if !enabled {
        return;
    }
    let hwnd = WINDOW.load(Ordering::SeqCst);
    if hwnd.is_null() {
        // No icon yet: the daemon failed to start. `tinydictw` has no console to show that on.
        if urgent && std::env::var_os("TINYDICT_NO_CONSOLE").is_some() {
            let text = wide(&format!("{summary}\n\n{body}"));
            unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), wide("tinydict").as_ptr(), MB_OK | MB_ICONERROR | MB_SETFOREGROUND) };
        }
        return;
    }
    let mut data = icon_data(hwnd);
    data.uFlags = NIF_INFO;
    copy_wide(&mut data.szInfoTitle, summary);
    // an empty text would show no balloon at all
    copy_wide(&mut data.szInfo, if body.is_empty() { " " } else { body });
    data.dwInfoFlags = if urgent { NIIF_ERROR } else { NIIF_INFO };
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    data
}

fn add_icon(hwnd: HWND) -> bool {
    let mut data = icon_data(hwnd);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    data.hIcon = ICON.load(Ordering::SeqCst);
    copy_wide(&mut data.szTip, TIP.get().map(String::as_str).unwrap_or("tinydict"));
    unsafe { Shell_NotifyIconW(NIM_ADD, &data) != 0 }
}

/// A 32x32 icon in the HUD's style: a dark disc with five light waveform bars.
/// The image is symmetric top to bottom, so the row order of the bits does not matter.
fn make_icon() -> HICON {
    const N: usize = 32;
    const BARS: [(f32, f32); 5] = [(8.0, 3.0), (12.0, 6.5), (16.0, 9.5), (20.0, 6.5), (24.0, 3.0)];
    let mut bgra = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let (px, py) = (x as f32 + 0.5 - 16.0, y as f32 + 0.5 - 16.0);
            let disc = (15.5 - (px * px + py * py).sqrt()).clamp(0.0, 1.0);
            let mut bar = 0.0f32;
            for (cx, half) in BARS {
                let (dx, dy) = ((px + 16.0 - cx).abs() - 1.4, py.abs() - half);
                bar = bar.max((0.5 - dx.max(dy)).clamp(0.0, 1.0));
            }
            // straight (not premultiplied) alpha, as icons expect
            let mix = |dark: f32, light: f32| (dark + (light - dark) * bar).round() as u8;
            let o = (y * N + x) * 4;
            bgra[o] = mix(42.0, 242.0);
            bgra[o + 1] = mix(36.0, 235.0);
            bgra[o + 2] = mix(34.0, 232.0);
            bgra[o + 3] = (disc * 255.0).round() as u8;
        }
    }
    // The AND mask is ignored for 32-bit icons with an alpha channel.
    let mask = vec![0u8; N * N / 8];
    unsafe { CreateIcon(GetModuleHandleW(std::ptr::null()), N as i32, N as i32, 1, 32, mask.as_ptr(), bgra.as_ptr()) }
}

fn show_menu(hwnd: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(TIP.get().map(String::as_str).unwrap_or("tinydict")).as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, MENU_QUIT, wide("Quit tinydict").as_ptr());
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // Required so the menu closes when the user clicks elsewhere.
        SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, at.x, at.y, 0, hwnd, std::ptr::null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        if picked as usize == MENU_QUIT {
            if let Some(tx) = TX.get() {
                let _ = tx.send(Msg::Quit);
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_TRAY {
        let event = lparam as u32 & 0xffff;
        if event == WM_RBUTTONUP || event == WM_CONTEXTMENU || event == WM_LBUTTONUP {
            show_menu(hwnd);
        }
        return 0;
    }
    if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) {
        add_icon(hwnd);
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn run(ready: Sender<()>) -> Result<(), String> {
    // SAFETY: plain Win32 window setup; the window is owned and pumped by this thread.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide("tinydict-tray");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        if RegisterClassW(&wc) == 0 {
            return Err("RegisterClassW failed".into());
        }
        // A hidden top-level window that only receives the icon's messages.
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide("tinydict").as_ptr(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
        if hwnd.is_null() {
            return Err("CreateWindowExW failed".into());
        }
        TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::Relaxed);
        ICON.store(make_icon(), Ordering::SeqCst);
        if !add_icon(hwnd) {
            return Err("Shell_NotifyIconW failed".into());
        }
        WINDOW.store(hwnd, Ordering::SeqCst);
        let _ = ready.send(());

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
