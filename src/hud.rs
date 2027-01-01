//! On-screen recording HUD: a small floating pill near the bottom of the screen
//! with a pulsing red dot + audio-reactive waveform while recording and
//! bouncing dots while transcribing, then it disappears.
//!
//! Rendered entirely on the CPU into a small float RGBA buffer (this file) and
//! shown by the platform backend in a click-through window that never steals
//! focus: an X11 override-redirect window (`linux/hud.rs`) or a Windows layered
//! window (`windows/hud.rs`).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::thread;

#[cfg_attr(windows, path = "windows/hud.rs")]
#[cfg_attr(not(windows), path = "linux/hud.rs")]
mod backend;

const PILL_W: usize = 140;
const PILL_H: usize = 34;
const WIN_W: usize = PILL_W;
const WIN_H: usize = PILL_H;

const STATE_HIDDEN: u8 = 0;
const STATE_RECORDING: u8 = 1;
const STATE_TRANSCRIBING: u8 = 2;

static ENABLED: AtomicBool = AtomicBool::new(false);
static STATE: AtomicU8 = AtomicU8::new(STATE_HIDDEN);
static LEVEL: AtomicU32 = AtomicU32::new(0);

/// Start the HUD thread if enabled. Never fails the daemon; window-system errors are logged.
pub fn spawn(enabled: bool) {
    if !enabled {
        return;
    }
    ENABLED.store(true, Ordering::SeqCst);
    thread::spawn(|| {
        if let Err(e) = backend::run() {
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

// ---------------------------------------------------------------------------
// CPU renderer
// ---------------------------------------------------------------------------

#[inline]
fn mix(a: (f32, f32, f32), b: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    let t = t.clamp(0.0, 1.0);
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

/// Neutral light ink used by the waveform and dots.
fn accent(f: f32) -> (f32, f32, f32) {
    let _ = f;
    (232.0, 235.0, 242.0)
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

/// Source-over blend of an unpremultiplied colour with coverage `cov`; the buffer holds
/// premultiplied colour and accumulated alpha (0..255).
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
    buf[i + 3] = 255.0 * sa + buf[i + 3] * inv;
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

    // --- pill body and hairline border -------------------------------------
    let (border_col, border_alpha) = if state == STATE_TRANSCRIBING {
        ((255.0, 255.0, 255.0), 0.16)
    } else {
        ((255.0, 255.0, 255.0), 0.10)
    };
    for y in 0..WIN_H {
        for x in 0..WIN_W {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let d = sd_rbox(px, py, cx, cy, hw, hh, radius);
            if d < 0.75 {
                let cov = (0.5 - d).clamp(0.0, 1.0);
                let g = (py / WIN_H as f32).clamp(0.0, 1.0);
                let col = mix((34.0, 36.0, 42.0), (21.0, 23.0, 28.0), g);
                blend_px(buf, x, y, col, cov);
                // thin 1px hairline inset from the shaped window edge
                let inner_cov = (0.5 - (d + 1.1)).clamp(0.0, 1.0);
                let ring = (cov - inner_cov).max(0.0);
                if ring > 0.0 {
                    blend_px(buf, x, y, border_col, ring * border_alpha);
                }
            }
        }
    }

    // --- contents ----------------------------------------------------------
    if state == STATE_TRANSCRIBING {
        let n = 3;
        let spacing = 11.0;
        for i in 0..n {
            let xi = i as f32 - (n as f32 - 1.0) / 2.0;
            let x = cx + xi * spacing;
            let ph = t * 5.0 - i as f32 * 0.9;
            let p = (0.5 + 0.5 * ph.sin()).powf(2.4);
            let r = 2.1 + 0.9 * p;
            let col = accent(0.0);
            draw_glow(buf, x, cy, r, r, r, col, 0.14, 2.6);
            draw_round_rect(buf, x, cy, r, r, r, col, 0.35 + 0.55 * p);
        }
    } else {
        // understated pulsing record dot
        let pulse = 0.5 + 0.5 * (t * 5.6).sin();
        let dx = 19.0;
        let r = 2.5 + 0.35 * pulse;
        draw_glow(buf, dx, cy, r, r, r, (255.0, 96.0, 96.0), 0.20, 3.2);
        draw_round_rect(buf, dx, cy, r, r, r, (255.0, 104.0, 104.0), 0.72 + 0.26 * pulse);

        // minimal audio-reactive waveform
        let n = 13;
        let spacing = 6.0;
        let center_x = 82.0;
        for i in 0..n {
            let xi = i as f32 - (n as f32 - 1.0) / 2.0;
            let x = center_x + xi * spacing;
            let edge = 1.0 - (xi / 6.0).abs();
            let taper = 0.55 + 0.45 * edge.powf(1.2);
            let env = (0.16 + 0.84 * level) * taper;
            let w1 = (t * 4.6 - i as f32 * 0.5).sin() * 0.5 + 0.5;
            let w2 = (t * 7.4 + i as f32 * 1.31).sin().abs();
            let shape = (0.22 + 0.58 * w1 + 0.20 * w2).clamp(0.08, 1.0);
            let half = 1.5 + 8.0 * env * shape;
            let col = accent(i as f32 / (n as f32 - 1.0));
            let alpha = (0.45 + 0.45 * edge) * (0.62 + 0.38 * (half - 1.5) / 8.0).min(1.0);
            draw_round_rect(buf, x, cy, 1.35, half, 1.35, col, alpha);
        }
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
}
