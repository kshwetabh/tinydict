//! Windows presentation of the HUD: a layered, topmost popup window updated
//! with `UpdateLayeredWindow`. Per-pixel alpha gives the pill its rounded
//! silhouette, `WS_EX_TRANSPARENT` makes it click-through and
//! `WS_EX_NOACTIVATE` keeps it from ever taking focus. It appears on the
//! monitor of the window being dictated into.

use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromWindow, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetForegroundWindow, HWND_TOPMOST, MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::{LEVEL, STATE, STATE_HIDDEN, WIN_H, WIN_W, render_frame};
use crate::winutil::wide;

/// Gap between the pill and the bottom of the monitor's work area (above the taskbar).
const BOTTOM_GAP: i32 = 28;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Bottom centre of the work area of the monitor that has the foreground window.
fn position() -> POINT {
    unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return POINT { x: 0, y: 0 };
        }
        let work = info.rcWork;
        POINT { x: work.left + (work.right - work.left - WIN_W as i32) / 2, y: work.bottom - WIN_H as i32 - BOTTOM_GAP }
    }
}

pub fn run() -> Result<(), String> {
    // SAFETY: the window, DC and bitmap are created, used and kept by this thread only;
    // `pixels` covers exactly the WIN_W x WIN_H 32-bit DIB section, which lives as long as the thread.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide("tinydict-hud");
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
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            WIN_W as i32,
            WIN_H as i32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowExW failed".into());
        }

        // Top-down 32-bit DIB that UpdateLayeredWindow reads premultiplied BGRA from.
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: WIN_W as i32,
            biHeight: -(WIN_H as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if dc.is_null() || bitmap.is_null() || bits.is_null() {
            return Err("CreateDIBSection failed".into());
        }
        SelectObject(dc, bitmap);
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, WIN_W * WIN_H * 4);
        let mut scratch: Vec<f32> = vec![0.0; WIN_W * WIN_H * 4];

        crate::log!("hud: ready ({WIN_W}x{WIN_H} pill)");

        let size = SIZE { cx: WIN_W as i32, cy: WIN_H as i32 };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let raise = || SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);

        let mut visible = false;
        let mut shown_state = STATE_HIDDEN;
        let mut level_smooth = 0.0f32;
        let mut at = origin;
        let t0 = Instant::now();
        let mut last_frame = t0;
        let mut last_raise = t0;
        let mut msg: MSG = std::mem::zeroed();

        loop {
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            let state = STATE.load(Ordering::Relaxed);
            let now = Instant::now();
            let dt = (now - last_frame).as_secs_f32().min(0.1);
            last_frame = now;

            if state == STATE_HIDDEN {
                if visible {
                    ShowWindow(hwnd, SW_HIDE);
                    visible = false;
                    shown_state = STATE_HIDDEN;
                }
                thread::sleep(Duration::from_millis(20));
                continue;
            }

            let target = f32::from_bits(LEVEL.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            let rate = if target > level_smooth { 22.0 } else { 6.0 };
            level_smooth += (target - level_smooth) * (1.0 - (-rate * dt).exp());

            render_frame(&mut scratch, state, t0.elapsed().as_secs_f32(), level_smooth);
            to_premultiplied_bgra(&scratch, pixels);

            if !visible {
                at = position();
            }
            UpdateLayeredWindow(hwnd, std::ptr::null_mut(), &at, &size, dc, &origin, 0, &blend, ULW_ALPHA);
            if !visible || state != shown_state {
                if !visible {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                raise();
                visible = true;
                shown_state = state;
                last_raise = now;
            } else if now.duration_since(last_raise) > Duration::from_millis(750) {
                // Stay above windows that became topmost after the HUD was shown.
                raise();
                last_raise = now;
            }

            thread::sleep(Duration::from_millis(16));
        }
    }
}

/// Convert the float buffer (premultiplied colour, alpha 0..255) to the BGRA bytes of the DIB.
fn to_premultiplied_bgra(src: &[f32], out: &mut [u8]) {
    for (i, px) in src.chunks_exact(4).enumerate() {
        let o = i * 4;
        let a = px[3].clamp(0.0, 255.0).round();
        out[o] = px[2].clamp(0.0, a).round() as u8;
        out[o + 1] = px[1].clamp(0.0, a).round() as u8;
        out[o + 2] = px[0].clamp(0.0, a).round() as u8;
        out[o + 3] = a as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_premultiplied_bgra() {
        let mut out = [0u8; 8];
        to_premultiplied_bgra(&[10.0, 20.0, 30.0, 255.0, 200.0, 100.0, 50.0, 128.0], &mut out);
        assert_eq!(out, [30, 20, 10, 255, 50, 100, 128, 128]);
    }

    #[test]
    fn pill_is_opaque_inside_and_transparent_in_the_corners() {
        let mut frame = vec![0.0f32; WIN_W * WIN_H * 4];
        render_frame(&mut frame, super::super::STATE_RECORDING, 0.3, 0.5);
        let alpha = |x: usize, y: usize| frame[(y * WIN_W + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0.0);
        assert_eq!(alpha(WIN_W - 1, WIN_H - 1), 0.0);
        assert!(alpha(WIN_W / 2, WIN_H / 2) > 254.0);
    }
}
