//! X11 presentation of the HUD: a click-through, override-redirect window fed
//! with XPutImage. The window is clipped to a rounded pill silhouette with the
//! X Shape extension, so it looks the same with or without a compositor (no
//! transparency required) and never steals focus or blocks mouse clicks.

use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::shape::{self, ConnectionExt as ShapeExt};
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as WrapperExt;
use x11rb::rust_connection::RustConnection;

use super::{LEVEL, PILL_H, STATE, STATE_HIDDEN, WIN_H, WIN_W, render_frame};

const BOTTOM_GAP: i16 = 44;

pub fn run() -> Result<(), String> {
    let (conn, screen_num) = RustConnection::connect(None).map_err(|e| format!("X connect: {e}"))?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let sw = screen.width_in_pixels as i16;
    let sh = screen.height_in_pixels as i16;
    let depth = screen.root_depth;

    let win = conn.generate_id().map_err(|e| format!("X id: {e}"))?;
    let x = (sw - WIN_W as i16) / 2;
    let y = sh - WIN_H as i16 - BOTTOM_GAP;
    let aux = CreateWindowAux::new()
        .override_redirect(1u32)
        .background_pixel(0)
        .border_pixel(0)
        .event_mask(EventMask::NO_EVENT);
    conn.create_window(
        depth,
        win,
        root,
        x,
        y,
        WIN_W as u16,
        WIN_H as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &aux,
    )
    .map_err(|e| format!("create_window: {e}"))?
    .check()
    .map_err(|e| format!("create_window: {e}"))?;

    // Debug-friendly name so tools/tests can find the HUD window.
    let _ = conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, b"tinydict-hud");
    let _ = conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"tinydict\0Tinydict\0");

    // Clip the window to the rounded pill silhouette (per-row rectangles
    // approximating the circular end caps); the corners outside are cut away.
    let r = PILL_H as f32 / 2.0;
    let mut rects = Vec::with_capacity(PILL_H);
    for row in 0..PILL_H {
        let dy = row as f32 + 0.5 - r;
        let half_chord = (r * r - dy * dy).max(0.0).sqrt();
        let inset = (r - half_chord - 0.5).ceil().max(0.0) as u16;
        rects.push(Rectangle { x: inset as i16, y: row as i16, width: (WIN_W as u16).saturating_sub(2 * inset), height: 1 });
    }
    conn.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, ClipOrdering::UNSORTED, win, 0, 0, &rects)
        .map_err(|e| format!("shape bounding: {e}"))?
        .check()
        .map_err(|e| format!("shape bounding: {e}"))?;

    // Click-through: empty input shape.
    conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, win, 0, 0, &[])
        .map_err(|e| format!("shape input: {e}"))?
        .check()
        .map_err(|e| format!("shape input: {e}"))?;

    let pixmap = conn.generate_id().map_err(|e| format!("X id: {e}"))?;
    conn.create_pixmap(depth, pixmap, win, WIN_W as u16, WIN_H as u16)
        .map_err(|e| format!("create_pixmap: {e}"))?;
    let gc = conn.generate_id().map_err(|e| format!("X id: {e}"))?;
    conn.create_gc(gc, win, &CreateGCAux::new())
        .map_err(|e| format!("create_gc: {e}"))?;

    let mut scratch: Vec<f32> = vec![0.0; WIN_W * WIN_H * 4];
    let mut pixels: Vec<u8> = vec![0; WIN_W * WIN_H * 4];

    crate::log!("hud: ready ({WIN_W}x{WIN_H} pill)");

    let mut visible = false;
    let mut shown_state = STATE_HIDDEN;
    let mut level_smooth = 0.0f32;
    let t0 = Instant::now();
    let mut last_frame = t0;
    let mut last_raise = t0;

    loop {
        let state = STATE.load(Ordering::Relaxed);
        let now = Instant::now();
        let dt = (now - last_frame).as_secs_f32().min(0.1);
        last_frame = now;

        if state == STATE_HIDDEN {
            if visible {
                let _ = conn.unmap_window(win);
                let _ = conn.flush();
                visible = false;
                shown_state = STATE_HIDDEN;
            }
            thread::sleep(Duration::from_millis(20));
            continue;
        }

        let target = f32::from_bits(LEVEL.load(Ordering::Relaxed)).clamp(0.0, 1.0);
        let rate = if target > level_smooth { 22.0 } else { 6.0 };
        level_smooth += (target - level_smooth) * (1.0 - (-rate * dt).exp());

        let t = t0.elapsed().as_secs_f32();
        render_frame(&mut scratch, state, t, level_smooth);
        to_bgra(&scratch, &mut pixels);

        let _ = conn.put_image(
            ImageFormat::Z_PIXMAP,
            pixmap,
            gc,
            WIN_W as u16,
            WIN_H as u16,
            0,
            0,
            0,
            depth,
            &pixels,
        );
        if !visible || state != shown_state {
            if !visible {
                let _ = conn.map_window(win);
            }
            let _ = conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
            visible = true;
            shown_state = state;
            last_raise = now;
        } else if now.duration_since(last_raise) > Duration::from_millis(750) {
            // Keep above fullscreen windows (override-redirect is unmanaged).
            let _ = conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
            last_raise = now;
        }
        let _ = conn.copy_area(pixmap, win, gc, 0, 0, 0, 0, WIN_W as u16, WIN_H as u16);
        let _ = conn.flush();

        thread::sleep(Duration::from_millis(16));
    }
}

/// Convert the float RGBA scratch buffer to little-endian BGRA pixels.
fn to_bgra(src: &[f32], out: &mut [u8]) {
    for (i, px) in src.chunks_exact(4).enumerate() {
        let o = i * 4;
        out[o] = px[2].clamp(0.0, 255.0).round() as u8;
        out[o + 1] = px[1].clamp(0.0, 255.0).round() as u8;
        out[o + 2] = px[0].clamp(0.0, 255.0).round() as u8;
        out[o + 3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_bgra_with_opaque_alpha() {
        let mut buf = vec![0.0f32; 4];
        buf.copy_from_slice(&[10.0, 20.0, 30.0, 255.0]);
        let mut out = [0u8; 4];
        to_bgra(&buf, &mut out);
        assert_eq!(out, [30, 20, 10, 255]);
    }
}
