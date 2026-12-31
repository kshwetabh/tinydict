//! tinydict daemon: grab Ctrl+Space, record via parec, transcribe with TinyASR,
//! type the result into the focused window via xdotool.

use std::process::Child;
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
    Recording { child: Child, started: Instant },
    Stopping { child: Child },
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
    hud::spawn(cfg.hud);
    hotkey::spawn(tx.clone());
    notify::send(cfg.notify, "tinydict ready", "Ctrl+Space to dictate", false);
    let mut state = State::Idle;
    let res = event_loop(&cfg, &tx, &rx, &models, &mut state);
    hud::hide();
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
            Msg::Toggle => start_or_stop(state, cfg, tx, "toggle"),
            Msg::HotkeyPressed => match cfg.mode {
                Mode::Toggle => start_or_stop(state, cfg, tx, "hotkey"),
                Mode::Hold => start_if_idle(state, cfg, tx, "hotkey"),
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
                if let State::Recording { child, .. } | State::Stopping { child } = state {
                    audio::stop(child);
                    let _ = child.wait();
                }
                hud::hide();
                crate::log!("quit requested");
                return Ok(());
            }
        }
    }
}

fn start_if_idle(state: &mut State, cfg: &Config, tx: &Sender<Msg>, why: &str) {
    if !matches!(state, State::Idle) {
        crate::log!("busy; ignoring start ({why})");
        return;
    }
    match audio::start(&cfg.source, tx.clone()) {
        Ok(child) => {
            *state = State::Recording { child, started: Instant::now() };
            crate::log!("recording started ({why})");
            hud::set_level(0.0);
            hud::show_recording();
            notify::send(cfg.notify, "🎤 Listening", "Ctrl+Space to stop", false);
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
        State::Recording { mut child, started } => {
            audio::stop(&mut child);
            crate::log!("recording stopped after {:.2}s", started.elapsed().as_secs_f64());
            *state = State::Stopping { child };
            hud::show_transcribing();
            notify::send(cfg.notify, "✍️ Transcribing…", "", false);
        }
        other => *state = other,
    }
}

fn start_or_stop(state: &mut State, cfg: &Config, tx: &Sender<Msg>, why: &str) {
    match state {
        State::Idle => start_if_idle(state, cfg, tx, why),
        State::Recording { .. } => stop_if_recording(state, cfg),
        State::Stopping { .. } | State::Transcribing => crate::log!("busy; ignoring toggle ({why})"),
    }
}

fn handle_capture_done(samples: Vec<f32>, stderr: String, state: &mut State, cfg: &Config, tx: &Sender<Msg>, models: &Arc<Models>) {
    let cur = std::mem::replace(state, State::Idle);
    let mut child = match cur {
        State::Recording { child, .. } | State::Stopping { child } => child,
        other => {
            *state = other;
            crate::log!("stray CaptureDone ignored");
            return;
        }
    };
    let status = child.wait(); // reap parec
    if samples.is_empty() {
        hud::hide();
        crate::log!(
            "no audio captured (parec status {:?}){}",
            status.ok().and_then(|s| s.code()),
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
        let para = transcribe::para_file(&cfg);
        let res = transcribe::transcribe_pcm(&models, &samples, &cfg.lang, cfg.beam, para.as_deref());
        let elapsed = t.elapsed().as_secs_f64();
        match res {
            Ok(text) if text.is_empty() => {
                crate::log!("transcribed {dur:.2}s in {elapsed:.2}s -> no speech");
                notify::send(cfg.notify, "tinydict: heard nothing", "try speaking a bit louder", false);
            }
            Ok(text) => {
                crate::log!(
                    "transcribed {dur:.2}s in {elapsed:.2}s ({:.1}x rt), {} chars: {:?}",
                    dur / elapsed.max(1e-9),
                    text.chars().count(),
                    text
                );
                match inject::type_text(&text, cfg.type_delay_ms) {
                    Ok(()) => crate::log!("typed {} chars", text.chars().count()),
                    Err(e) => {
                        crate::log!("typing failed: {e}");
                        notify::send(cfg.notify, "tinydict: typing failed", &e, true);
                    }
                }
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
