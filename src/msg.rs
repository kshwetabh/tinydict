//! Messages funneled into the daemon main loop from the X11 hotkey thread, the
//! Unix-socket IPC server, the capture reader, and the transcription worker.

pub enum Msg {
    HotkeyPressed,
    HotkeyReleased,
    HotkeyError(String),
    Toggle,
    Quit,
    CaptureDone { samples: Vec<f32>, stderr: String },
    JobDone,
}
