//! Microphone capture via PipeWire's `parec` (PulseAudio protocol, already the
//! default on this Debian 13 / XFCE box). PipeWire resamples to 16 kHz mono
//! s16le server-side, so each captured sample is fed straight to TinyASR.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;

use crate::msg::Msg;

/// A running capture: the `parec` child process.
pub struct Capture(Child);

impl Capture {
    /// Ask `parec` to stop; the reader thread then sees EOF and reports the audio.
    pub fn stop(&mut self) {
        if let Ok(pid) = i32::try_from(self.0.id()) {
            // SIGTERM (not kill()) so parec flushes the pipe cleanly.
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }

    /// Reap `parec`; returns how it ended, for the log.
    pub fn finish(mut self) -> String {
        format!("parec status {:?}", self.0.wait().ok().and_then(|s| s.code()))
    }
}

/// Start `parec`; a reader thread drains stdout and sends `Msg::CaptureDone`
/// with the captured 16 kHz mono f32 samples once the process closes the pipe.
/// stderr is collected too, so an immediate parec failure has a readable reason.
/// `sink` (streaming transcription) also gets the samples as they arrive; it is dropped
/// when the recording ends.
pub fn start(source: &str, tx: Sender<Msg>, sink: Option<Sender<Vec<f32>>>) -> Result<Capture, String> {
    let mut cmd = Command::new("parec");
    cmd.args(["--raw", "--rate=16000", "--channels=1", "--format=s16le", "--latency-msec=50"]);
    if !source.is_empty() {
        cmd.arg(format!("--device={source}"));
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("cannot start parec: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("parec: no stdout pipe")?;
    let mut stderr = child.stderr.take().ok_or("parec: no stderr pipe")?;
    std::thread::spawn(move || {
        // Drain stderr concurrently so parec can never block on a full pipe.
        let err_thread = std::thread::spawn(move || {
            let mut e = Vec::new();
            let mut buf = [0u8; 512];
            loop {
                match stderr.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => e.extend_from_slice(&buf[..n]),
                    Err(x) if x.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            String::from_utf8_lossy(&e).trim().to_string()
        });
        let mut raw: Vec<u8> = Vec::with_capacity(64 * 1024);
        let mut chunk = [0u8; 8192];
        let mut sent = 0usize;
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&chunk[..n]);
                    // Pass on the whole samples read so far (a read may end in the middle of one).
                    if let Some(sink) = &sink {
                        let whole = raw.len() & !1;
                        if whole > sent {
                            let _ = sink.send(raw[sent..whole].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect());
                            sent = whole;
                        }
                    }
                    // Feed the HUD waveform with the current chunk's loudness.
                    let pairs = n / 2;
                    if pairs > 0 {
                        let mut sum = 0.0f64;
                        for c in chunk[..pairs * 2].chunks_exact(2) {
                            let s = i16::from_le_bytes([c[0], c[1]]) as f64 / 32768.0;
                            sum += s * s;
                        }
                        let rms = (sum / pairs as f64).sqrt() as f32;
                        crate::hud::set_level((rms * 6.0).sqrt().clamp(0.0, 1.0));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        // the streaming transcription finishes once its sender is gone
        drop(sink);
        let samples: Vec<f32> = raw.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        let stderr = err_thread.join().unwrap_or_default();
        let _ = tx.send(Msg::CaptureDone { samples, stderr });
    });
    Ok(Capture(child))
}
