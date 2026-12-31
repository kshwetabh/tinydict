//! On-screen recording HUD: a small floating pill near the bottom of the screen
//! with a pulsing red dot + audio-reactive waveform while recording and
//! bouncing dots while transcribing, then it disappears.
//!
//! Rendered entirely on the CPU into a small BGRA buffer and pushed to a
//! click-through, override-redirect X11 window via XPutImage. The window is
//! clipped to a rounded pill silhouette with the X Shape extension, so it looks
//! the same with or without a compositor (no transparency required) and never
//! steals focus or blocks mouse clicks.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::shape::{self, ConnectionExt as ShapeExt};
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as WrapperExt;
use x11rb::rust_connection::RustConnection;

const PILL_W: usize = 232;
const PILL_H: usize = 52;
const WIN_W: usize = PILL_W;
const WIN_H: usize = PILL_H;
const BOTTOM_GAP: i16 = 52;

const STATE_HIDDEN: u8 = 0;
const STATE_RECORDING: u8 = 1;
const STATE_TRANSCRIBING: u8 = 2;

static ENABLED: AtomicBool = AtomicBool::new(false);
static STATE: AtomicU8 = AtomicU8::new(STATE_HIDDEN);
static LEVEL: AtomicU32 = AtomicU32::new(0);

/// Start the HUD thread if enabled. Never fails the daemon; X errors are logged.
pub fn spawn(enabled: bool) {
    if !enabled {
        return;
    }
    ENABLED.store(true, Ordering::SeqCst);
    thread::spawn(|| {
        if let Err(e) = run() {
            ENABLED.store(false, Ordering::SeqCst);
            crate::log!("hud disabled: {e}");
        }
    });
}

pub fn show_recording() {
    if ENABLED.load(Ordering::Relaxed) {
        STATE.store(STATE_RECORDING, Ordering::Relaxed);
    }
}

pub fn show_transcribing() {
    if ENABLED.load(Ordering::Relaxed) {
        STATE.store(STATE_TRANSCRIBING, Ordering::Relaxed);
    }
}

pub fn hide() {
    STATE.store(STATE_HIDDEN, Ordering::Relaxed);
}

/// Feed captured audio level (roughly 0..1) for the waveform animation.
pub fn set_level(level: f32) {
    if ENABLED.load(Ordering::Relaxed) {
        LEVEL.store(level.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

fn run() -> Result<(), String> {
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

// ---------------------------------------------------------------------------
// CPU renderer
// ---------------------------------------------------------------------------

#[inline]
fn mix(a: (f32, f32, f32), b: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    let t = t.clamp(0.0, 1.0);
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

/// Teal -> sky -> violet gradient used by the waveform and dots.
fn accent(f: f32) -> (f32, f32, f32) {
    let teal = (94.0, 234.0, 212.0);
    let sky = (96.0, 165.0, 250.0);
    let violet = (192.0, 132.0, 252.0);
    if f < 0.5 {
        mix(teal, sky, f * 2.0)
    } else {
        mix(sky, violet, (f - 0.5) * 2.0)
    }
}

/// Signed distance to a rounded box centred at (cx, cy); negative inside.
#[inline]
fn sd_rbox(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let r = r.min(hw).min(hh);
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// Source-over blend of an unpremultiplied colour with coverage `cov`.
#[inline]
fn blend_px(buf: &mut [f32], x: usize, y: usize, col: (f32, f32, f32), cov: f32) {
    if cov <= 0.0 || x >= WIN_W || y >= WIN_H {
        return;
    }
    let sa = cov.min(1.0);
    let inv = 1.0 - sa;
    let i = (y * WIN_W + x) * 4;
    buf[i] = col.0 * sa + buf[i] * inv;
    buf[i + 1] = col.1 * sa + buf[i + 1] * inv;
    buf[i + 2] = col.2 * sa + buf[i + 2] * inv;
    buf[i + 3] = 255.0;
}

fn draw_round_rect(buf: &mut [f32], cx: f32, cy: f32, hw: f32, hh: f32, r: f32, col: (f32, f32, f32), alpha: f32) {
    let x0 = ((cx - hw - 1.0).floor().max(0.0) as usize).min(WIN_W - 1);
    let x1 = ((cx + hw + 1.0).ceil().max(0.0) as usize).min(WIN_W - 1);
    let y0 = ((cy - hh - 1.0).floor().max(0.0) as usize).min(WIN_H - 1);
    let y1 = ((cy + hh + 1.0).ceil().max(0.0) as usize).min(WIN_H - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = sd_rbox(x as f32 + 0.5, y as f32 + 0.5, cx, cy, hw, hh, r);
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_px(buf, x, y, col, cov * alpha);
            }
        }
    }
}

/// Soft halo around a rounded box (used for bar/glow highlights).
fn draw_glow(buf: &mut [f32], cx: f32, cy: f32, hw: f32, hh: f32, r: f32, col: (f32, f32, f32), alpha: f32, sigma: f32) {
    let pad = sigma * 2.6;
    let x0 = ((cx - hw - pad).floor().max(0.0) as usize).min(WIN_W - 1);
    let x1 = ((cx + hw + pad).ceil().max(0.0) as usize).min(WIN_W - 1);
    let y0 = ((cy - hh - pad).floor().max(0.0) as usize).min(WIN_H - 1);
    let y1 = ((cy + hh + pad).ceil().max(0.0) as usize).min(WIN_H - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = sd_rbox(x as f32 + 0.5, y as f32 + 0.5, cx, cy, hw, hh, r).max(0.0);
            let g = (-(d * d) / (2.0 * sigma * sigma)).exp();
            if g > 0.004 {
                blend_px(buf, x, y, col, g * alpha);
            }
        }
    }
}

fn render_frame(buf: &mut [f32], state: u8, t: f32, level: f32) {
    buf.fill(0.0);
    let cx = WIN_W as f32 / 2.0;
    let cy = WIN_H as f32 / 2.0;
    let hw = WIN_W as f32 / 2.0;
    let hh = WIN_H as f32 / 2.0;
    let radius = hh;

    // --- pill body and inner border ----------------------------------------
    let (border_col, border_alpha) = if state == STATE_TRANSCRIBING {
        ((192.0, 132.0, 252.0), 0.60)
    } else {
        ((255.0, 255.0, 255.0), 0.20)
    };
    for y in 0..WIN_H {
        for x in 0..WIN_W {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let d = sd_rbox(px, py, cx, cy, hw, hh, radius);
            if d < 0.75 {
                let cov = (0.5 - d).clamp(0.0, 1.0);
                let g = (py / WIN_H as f32).clamp(0.0, 1.0);
                let col = mix((40.0, 44.0, 62.0), (18.0, 20.0, 30.0), g);
                blend_px(buf, x, y, col, cov);
                // inner 1.5px border, inset a little from the shaped window edge
                let inner_cov = (0.5 - (d + 1.8)).clamp(0.0, 1.0);
                let ring = (cov - inner_cov).max(0.0);
                if ring > 0.0 {
                    blend_px(buf, x, y, border_col, ring * border_alpha);
                }
            }
        }
    }

    // --- contents ----------------------------------------------------------
    if state == STATE_TRANSCRIBING {
        let n = 5;
        let spacing = 17.0;
        for i in 0..n {
            let xi = i as f32 - (n as f32 - 1.0) / 2.0;
            let x = cx + xi * spacing;
            let ph = t * 5.5 - i as f32 * 0.85;
            let p = (0.5 + 0.5 * ph.sin()).powf(2.2);
            let r = 2.6 + 1.7 * p;
            let col = accent(i as f32 / (n as f32 - 1.0));
            draw_glow(buf, x, cy, r, r, r, col, 0.30, 4.5);
            draw_round_rect(buf, x, cy, r, r, r, col, 0.35 + 0.65 * p);
        }
    } else {
        // pulsing record dot
        let pulse = 0.5 + 0.5 * (t * 6.0).sin();
        let dx = 32.0;
        let r = 3.6 + 0.6 * pulse;
        draw_glow(buf, dx, cy, r, r, r, (255.0, 96.0, 96.0), 0.32, 5.0);
        draw_round_rect(buf, dx, cy, r, r, r, (255.0, 107.0, 107.0), 0.65 + 0.35 * pulse);

        // audio-reactive waveform
        let n = 13;
        let spacing = 10.0;
        let center_x = 130.0;
        for i in 0..n {
            let xi = i as f32 - (n as f32 - 1.0) / 2.0;
            let x = center_x + xi * spacing;
            let taper = 1.0 - (xi / 6.0).abs().powf(1.5) * 0.55;
            let env = (0.14 + 0.90 * level) * taper;
            let w1 = (t * 5.2 - i as f32 * 0.55).sin() * 0.5 + 0.5;
            let w2 = (t * 8.3 + i as f32 * 1.37).sin().abs();
            let shape = (0.20 + 0.60 * w1 + 0.20 * w2).clamp(0.05, 1.0);
            let half = 2.0 + 12.5 * env * shape;
            let col = accent(i as f32 / (n as f32 - 1.0));
            draw_glow(buf, x, cy, 2.0, half, 2.0, col, 0.22, 3.5);
            draw_round_rect(buf, x, cy, 2.0, half, 2.0, col, 0.95);
        }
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
    fn renders_recording_and_transcribing_frames() {
        let mut rec = vec![0.0f32; WIN_W * WIN_H * 4];
        let mut tr = vec![0.0f32; WIN_W * WIN_H * 4];
        render_frame(&mut rec, STATE_RECORDING, 0.7, 0.0);
        render_frame(&mut tr, STATE_TRANSCRIBING, 0.7, 0.0);
        let bright = |v: &Vec<f32>| v.chunks_exact(4).filter(|p| p[1] > 100.0).count();
        assert!(bright(&rec) > 50, "no waveform pixels");
        assert!(bright(&tr) > 30, "no transcribing dots");
        let differ = rec.iter().zip(tr.iter()).filter(|(a, b)| (*a - *b).abs() > 1.0).count();
        assert!(differ > 500, "frames look identical");
    }

    #[test]
    fn levels_change_waveform() {
        let mut a = vec![0.0f32; WIN_W * WIN_H * 4];
        let mut b = vec![0.0f32; WIN_W * WIN_H * 4];
        render_frame(&mut a, STATE_RECORDING, 1.0, 0.0);
        render_frame(&mut b, STATE_RECORDING, 1.0, 1.0);
        // loud speech lights up more bright (waveform-coloured) pixels than silence
        let bright = |v: &Vec<f32>| v.chunks_exact(4).filter(|p| p[1] > 100.0).count();
        assert!(bright(&b) > bright(&a) + 50, "{} vs {}", bright(&b), bright(&a));
    }

    #[test]
    fn converts_to_bgra_with_opaque_alpha() {
        let mut buf = vec![0.0f32; 4];
        buf.copy_from_slice(&[10.0, 20.0, 30.0, 255.0]);
        let mut out = [0u8; 4];
        to_bgra(&buf, &mut out);
        assert_eq!(out, [30, 20, 10, 255]);
    }
}
