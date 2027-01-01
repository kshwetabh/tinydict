//! Messages funneled into the daemon main loop from the hotkey thread, the
//! IPC server, the capture reader, and the transcription worker.

pub enum Msg {
    HotkeyPressed,
    HotkeyReleased,
    HotkeyError(String),
    Toggle,
    Quit,
    CaptureDone { samples: Vec<f32>, stderr: String },
    JobDone,
}
