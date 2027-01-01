//! tinydict daemon: grab the hotkey, record the microphone, transcribe with TinyASR,
//! type the result into the focused window (parec + xdotool on X11, waveIn + SendInput
//! on Windows).

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Instant;

use tinyasr::Models;

use crate::config::{Config, Mode};
use crate::msg::Msg;
use crate::{audio, hotkey, hud, inject, ipc, notify, transcribe};

enum State {
    Idle,
    Recording { capture: audio::Capture, started: Instant, live: Option<transcribe::Live> },
    Stopping { capture: audio::Capture, live: Option<transcribe::Live> },
    Transcribing,
}

pub fn run(verbose: bool) -> Result<(), String> {
    crate::log::init(verbose);
    let cfg = Config::load()?;
    let (tx, rx) = channel::<Msg>();
    ipc::spawn_server(tx.clone())?;
    crate::log!(
        "starting: lang={} model={} mode={:?} threads={} beam={}",
        cfg.lang,
        cfg.model,
        cfg.mode,
        cfg.threads,
        cfg.beam
    );
    let loaded = transcribe::load_models_timed(&cfg)?;
    crate::log!("models loaded in {:.3}s from {}", loaded.seconds, cfg.model_dir.display());
    let models = Arc::new(loaded.models);
    let hotkey = cfg.hotkey.label();
    notify::init(tx.clone(), &hotkey);
    hud::spawn(cfg.hud);
    hotkey::spawn(tx.clone(), cfg.hotkey);
    notify::status(cfg.notify, "tinydict ready", &format!("{hotkey} to dictate"));
    let mut state = State::Idle;
    let res = event_loop(&cfg, &tx, &rx, &models, &mut state);
    hud::hide();
    notify::shutdown();
    ipc::cleanup();
    crate::log!("daemon stopped");
    res
}

fn event_loop(cfg: &Config, tx: &Sender<Msg>, rx: &Receiver<Msg>, models: &Arc<Models>, state: &mut State) -> Result<(), String> {
    loop {
        let msg = match rx.recv() {
            Ok(m) => m,
            Err(_) => return Ok(()),
        };
        match msg {
            Msg::Toggle => start_or_stop(state, cfg, tx, models, "toggle"),
            Msg::HotkeyPressed => match cfg.mode {
                Mode::Toggle => start_or_stop(state, cfg, tx, models, "hotkey"),
                Mode::Hold => start_if_idle(state, cfg, tx, models, "hotkey"),
            },
            Msg::HotkeyReleased => {
                if cfg.mode == Mode::Hold {
                    stop_if_recording(state, cfg);
                }
            }
            Msg::HotkeyError(e) => {
                crate::log!("hotkey error: {e}");
                notify::send(cfg.notify, "tinydict: hotkey unavailable", &e, true);
            }
            Msg::CaptureDone { samples, stderr } => handle_capture_done(samples, stderr, state, cfg, tx, models),
            Msg::JobDone => {
                *state = State::Idle;
                crate::log!("ready");
            }
            Msg::Quit => {
                if let State::Recording { mut capture, .. } | State::Stopping { mut capture, .. } = std::mem::replace(state, State::Idle) {
                    capture.stop();
                    capture.finish();
                }
                hud::hide();
                crate::log!("quit requested");
                return Ok(());
            }
        }
    }
}

fn start_if_idle(state: &mut State, cfg: &Config, tx: &Sender<Msg>, models: &Arc<Models>, why: &str) {
    if !matches!(state, State::Idle) {
        crate::log!("busy; ignoring start ({why})");
        return;
    }
    // With streaming on, a transcriber follows the recording as it is made.
    let (live, sink) = match cfg.streaming {
        true => {
            let (live, sink) = transcribe::Live::start(models.clone(), cfg);
            (Some(live), Some(sink))
        }
        false => (None, None),
    };
    match audio::start(&cfg.source, tx.clone(), sink) {
        Ok(capture) => {
            *state = State::Recording { capture, started: Instant::now(), live };
            crate::log!("recording started ({why})");
            hud::set_level(0.0);
            hud::show_recording();
            notify::status(cfg.notify, "🎤 Listening", &format!("{} to stop", cfg.hotkey.label()));
        }
        Err(e) => {
            crate::log!("capture error: {e}");
            notify::send(cfg.notify, "tinydict: microphone error", &e, true);
        }
    }
}

fn stop_if_recording(state: &mut State, cfg: &Config) {
    let cur = std::mem::replace(state, State::Idle);
    match cur {
        State::Recording { mut capture, started, live } => {
            capture.stop();
            crate::log!("recording stopped after {:.2}s", started.elapsed().as_secs_f64());
            *state = State::Stopping { capture, live };
            hud::show_transcribing();
            notify::status(cfg.notify, "✍️ Transcribing…", "");
        }
        other => *state = other,
    }
}

fn start_or_stop(state: &mut State, cfg: &Config, tx: &Sender<Msg>, models: &Arc<Models>, why: &str) {
    match state {
        State::Idle => start_if_idle(state, cfg, tx, models, why),
        State::Recording { .. } => stop_if_recording(state, cfg),
        State::Stopping { .. } | State::Transcribing => crate::log!("busy; ignoring toggle ({why})"),
    }
}

fn handle_capture_done(samples: Vec<f32>, stderr: String, state: &mut State, cfg: &Config, tx: &Sender<Msg>, models: &Arc<Models>) {
    let cur = std::mem::replace(state, State::Idle);
    let (capture, live) = match cur {
        State::Recording { capture, live, .. } | State::Stopping { capture, live } => (capture, live),
        other => {
            *state = other;
            crate::log!("stray CaptureDone ignored");
            return;
        }
    };
    let status = capture.finish(); // reap parec
    if samples.is_empty() {
        hud::hide();
        crate::log!(
            "no audio captured ({status}){}",
            if stderr.is_empty() { String::new() } else { format!(": {stderr}") }
        );
        notify::send(cfg.notify, "tinydict: no audio", if stderr.is_empty() { "microphone returned no samples" } else { &stderr }, true);
        return;
    }
    let dur = samples.len() as f64 / 16000.0;
    crate::log!("captured {:.2}s of audio", dur);
    *state = State::Transcribing;
    let cfg = cfg.clone();
    let tx = tx.clone();
    let models = models.clone();
    thread::spawn(move || {
        let t = Instant::now();
        // A long recording was transcribed while it was made: only its last sentence is left.
        // Otherwise (streaming off, or a short recording) all of it is transcribed now.
        let (res, streamed) = match live.map(|l| l.finish()).transpose().map(Option::flatten) {
            Ok(Some(text)) => (Ok(text), true),
            Ok(None) => {
                let para = transcribe::para_file(&cfg);
                (transcribe::transcribe_pcm(&models, &samples, &cfg.lang, cfg.beam, para.as_deref()), false)
            }
            Err(e) => (Err(e), false),
        };
        let elapsed = t.elapsed().as_secs_f64();
        match res {
            Ok(text) if text.is_empty() => {
                crate::log!("transcribed {dur:.2}s in {elapsed:.2}s -> no speech");
                notify::send(cfg.notify, "tinydict: heard nothing", "try speaking a bit louder", false);
            }
            Ok(text) if streamed => {
                crate::log!("transcribed {dur:.2}s, {elapsed:.2}s after stop (streamed), {} chars: {:?}", text.chars().count(), text);
                insert(&cfg, &text);
            }
            Ok(text) => {
                crate::log!(
                    "transcribed {dur:.2}s in {elapsed:.2}s ({:.1}x rt), {} chars: {:?}",
                    dur / elapsed.max(1e-9),
                    text.chars().count(),
                    text
                );
                insert(&cfg, &text);
            }
            Err(e) => {
                crate::log!("transcription error: {e}");
                notify::send(cfg.notify, "tinydict: transcription failed", &e, true);
            }
        }
        hud::hide();
        let _ = tx.send(Msg::JobDone);
    });
}

fn insert(cfg: &Config, text: &str) {
    match inject::insert(text, cfg.insert, cfg.type_delay_ms) {
        Ok(done) => crate::log!("{done} {} chars", text.chars().count()),
        Err(e) => {
            crate::log!("typing failed: {e}");
            notify::send(cfg.notify, "tinydict: typing failed", &e, true);
        }
    }
}
