//! Microphone capture through the Windows waveform-audio API (winmm). The
//! device is opened at 16 kHz mono 16-bit, so Windows resamples from the
//! microphone's own format and each captured sample is fed straight to
//! TinyASR, as `parec` does on Linux.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Media::Audio::{
    CALLBACK_EVENT, HWAVEIN, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WAVEINCAPSW, WAVERR_BADFORMAT, WHDR_DONE, WHDR_INQUEUE, waveInAddBuffer, waveInClose,
    waveInGetDevCapsW, waveInGetNumDevs, waveInOpen, waveInPrepareHeader, waveInReset, waveInStart, waveInStop, waveInUnprepareHeader,
};
use windows_sys::Win32::Media::{MMSYSERR_ALLOCATED, MMSYSERR_BADDEVICEID, MMSYSERR_NODRIVER};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::msg::Msg;

const RATE: u32 = 16000;
/// 50 ms of 16 kHz mono s16le per buffer, which is also how often the HUD waveform is fed.
const CHUNK_BYTES: usize = 1600;
const BUFFERS: usize = 16;

/// A running capture: the thread that owns the waveIn device.
pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Ask the capture thread to stop; it then reports the audio with `Msg::CaptureDone`.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Wait for the device to be closed; returns how it ended, for the log.
    pub fn finish(mut self) -> String {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        "waveIn closed".into()
    }
}

/// Open the microphone; the capture thread sends `Msg::CaptureDone` with the
/// captured 16 kHz mono f32 samples once it is stopped (or the device fails).
/// `sink` (streaming transcription) also gets the samples as they arrive; it is dropped
/// when the recording ends.
pub fn start(source: &str, tx: Sender<Msg>, sink: Option<Sender<Vec<f32>>>) -> Result<Capture, String> {
    let device = find_device(source)?;
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();
    let flag = stop.clone();
    let thread = std::thread::spawn(move || capture(device, &flag, ready_tx, tx, sink));
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(Capture { stop, thread: Some(thread) }),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("the microphone capture thread stopped unexpectedly".into()),
    }
}

/// Recording devices as (waveIn id, name). winmm cuts names to 31 characters.
fn devices() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for id in 0..unsafe { waveInGetNumDevs() } {
        let mut caps: WAVEINCAPSW = unsafe { std::mem::zeroed() };
        if unsafe { waveInGetDevCapsW(id as usize, &mut caps, std::mem::size_of::<WAVEINCAPSW>() as u32) } == 0 {
            let name = caps.szPname;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            out.push((id, String::from_utf16_lossy(&name[..len])));
        }
    }
    out
}

/// `source` is "" (the default recording device), a waveIn device number, or part of a device name.
fn find_device(source: &str) -> Result<u32, String> {
    if source.is_empty() {
        return Ok(WAVE_MAPPER);
    }
    let all = devices();
    let want = source.to_lowercase();
    let found = all.iter().find(|(id, name)| {
        let name = name.to_lowercase();
        source.parse::<u32>() == Ok(*id) || name.contains(&want) || (name.chars().count() >= 31 && want.starts_with(&name))
    });
    match found {
        Some((id, name)) => {
            crate::log!("capture: source {source:?} -> device {id} ({name})");
            Ok(*id)
        }
        None => Err(format!(
            "no recording device matches source {source:?}; available: {}",
            all.iter().map(|(id, name)| format!("{id} = {name:?}")).collect::<Vec<_>>().join(", ")
        )),
    }
}

fn describe(rc: u32) -> String {
    match rc {
        MMSYSERR_BADDEVICEID => "no such recording device".into(),
        MMSYSERR_ALLOCATED => "the recording device is already in use".into(),
        MMSYSERR_NODRIVER => "no recording device or driver is present".into(),
        WAVERR_BADFORMAT => "the recording device cannot deliver 16 kHz mono audio".into(),
        _ => format!("waveIn error {rc}"),
    }
}

/// Append one returned buffer to `raw`, pass it on to `sink` and feed the HUD waveform with its loudness.
fn take(chunk: &[u8], raw: &mut Vec<u8>, sink: Option<&Sender<Vec<f32>>>) {
    raw.extend_from_slice(chunk);
    if let Some(sink) = sink.filter(|_| chunk.len() >= 2) {
        let _ = sink.send(chunk.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect());
    }
    let pairs = chunk.len() / 2;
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

fn capture(device: u32, stop: &AtomicBool, ready: Sender<Result<(), String>>, tx: Sender<Msg>, sink: Option<Sender<Vec<f32>>>) {
    let format = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 2, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 };
    let size = std::mem::size_of::<WAVEHDR>() as u32;
    let mut raw: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut error = String::new();
    // SAFETY: the headers and their data outlive the device (closed below), and once
    // the headers are handed to winmm they are only reached through `hdr`.
    unsafe {
        // winmm signals this event whenever it returns a filled buffer
        let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        let mut wave: HWAVEIN = std::ptr::null_mut();
        let mut rc = waveInOpen(&mut wave, device, &format, event as usize, 0, CALLBACK_EVENT);
        if rc != 0 {
            CloseHandle(event);
            let _ = ready.send(Err(format!("cannot open the microphone: {}", describe(rc))));
            return;
        }
        let mut data = vec![0u8; CHUNK_BYTES * BUFFERS];
        let data_ptr = data.as_mut_ptr();
        let mut headers: Vec<WAVEHDR> = (0..BUFFERS)
            .map(|i| {
                let mut h: WAVEHDR = std::mem::zeroed();
                h.lpData = data_ptr.add(i * CHUNK_BYTES);
                h.dwBufferLength = CHUNK_BYTES as u32;
                h
            })
            .collect();
        let hdr = headers.as_mut_ptr();
        for i in 0..BUFFERS {
            if rc == 0 {
                rc = waveInPrepareHeader(wave, hdr.add(i), size);
            }
            if rc == 0 {
                rc = waveInAddBuffer(wave, hdr.add(i), size);
            }
        }
        if rc == 0 {
            rc = waveInStart(wave);
        }
        let started = rc == 0;
        let _ = ready.send(if started { Ok(()) } else { Err(format!("cannot start recording: {}", describe(rc))) });

        // Buffers come back in the order they were queued, so `next` is always the oldest.
        let mut next = 0usize;
        'record: while started && !stop.load(Ordering::SeqCst) {
            WaitForSingleObject(event, 50);
            while (*hdr.add(next)).dwFlags & WHDR_DONE != 0 {
                let h = hdr.add(next);
                take(std::slice::from_raw_parts((*h).lpData, ((*h).dwBytesRecorded as usize).min(CHUNK_BYTES)), &mut raw, sink.as_ref());
                (*h).dwBytesRecorded = 0;
                rc = waveInAddBuffer(wave, h, size);
                if rc != 0 {
                    error = format!("the microphone stopped: {}", describe(rc));
                    break 'record;
                }
                next = (next + 1) % BUFFERS;
            }
        }

        // Stop marks the buffer being filled as done with what it holds; reset returns the rest.
        waveInStop(wave);
        waveInReset(wave);
        for _ in 0..BUFFERS {
            let h = hdr.add(next);
            let mut waited = 0;
            while (*h).dwFlags & WHDR_INQUEUE != 0 && waited < 300 {
                std::thread::sleep(Duration::from_millis(5));
                waited += 5;
            }
            if started && (*h).dwFlags & WHDR_DONE != 0 {
                take(std::slice::from_raw_parts((*h).lpData, ((*h).dwBytesRecorded as usize).min(CHUNK_BYTES)), &mut raw, sink.as_ref());
            }
            waveInUnprepareHeader(wave, h, size);
            next = (next + 1) % BUFFERS;
        }
        waveInClose(wave);
        CloseHandle(event);
        drop(headers);
        drop(data);
        if !started {
            return;
        }
    }
    // the streaming transcription finishes once its sender is gone
    drop(sink);
    let samples: Vec<f32> = raw.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
    let _ = tx.send(Msg::CaptureDone { samples, stderr: error });
}
