//! tinydict — hotkey voice dictation for this X11/XFCE laptop and for Windows, powered by TinyASR.

mod config;
mod daemon;
mod hud;
mod log;
mod msg;
mod paths;
mod transcribe;
mod wav;

// Platform backends: X11 + parec + xdotool in `linux/`, Win32 in `windows/`.
#[cfg_attr(windows, path = "windows/audio.rs")]
#[cfg_attr(not(windows), path = "linux/audio.rs")]
mod audio;
#[cfg_attr(windows, path = "windows/hotkey.rs")]
#[cfg_attr(not(windows), path = "linux/hotkey.rs")]
mod hotkey;
#[cfg_attr(windows, path = "windows/inject.rs")]
#[cfg_attr(not(windows), path = "linux/inject.rs")]
mod inject;
#[cfg_attr(windows, path = "windows/ipc.rs")]
#[cfg_attr(not(windows), path = "linux/ipc.rs")]
mod ipc;
#[cfg_attr(windows, path = "windows/notify.rs")]
#[cfg_attr(not(windows), path = "linux/notify.rs")]
mod notify;
#[cfg(windows)]
#[path = "windows/util.rs"]
mod winutil;

use std::time::Instant;

use config::Config;

fn main() {
    // Keep the heap compact: model loading and transcriber scratch buffers otherwise leave
    // multiple glibc arenas' worth of freed pages mapped in the long-lived daemon.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
    }
    // On a CPU with performance and efficiency cores, stay on the performance cores.
    #[cfg(windows)]
    winutil::prefer_performance_cores();
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run(&args));
}

fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        None | Some("help") | Some("-h") | Some("--help") => {
            print_help();
            0
        }
        Some("version") | Some("-v") | Some("--version") => {
            println!("tinydict {} (tinyasr api v{}, model {})", env!("CARGO_PKG_VERSION"), tinyasr::version(), Config::default().model);
            0
        }
        Some("file") => cmd_file(&args[1..]),
        Some("daemon") => {
            let verbose = args[1..].iter().any(|a| a == "--verbose" || a == "-v");
            match daemon::run(verbose) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("tinydict: {e}");
                    if crate::log::is_initialized() {
                        crate::log!("daemon error: {e}");
                        notify::send(true, "tinydict failed to start", &e, true);
                    }
                    1
                }
            }
        }
        Some("toggle") => cmd_ipc("toggle"),
        Some("quit") => cmd_ipc("quit"),
        other => {
            eprintln!("tinydict: unknown command {other:?}\n");
            print_help();
            2
        }
    }
}

fn print_help() {
    let cfg = Config::default();
    println!(
        r#"tinydict {ver} — offline voice dictation for X11 and Windows (TinyASR)

USAGE:
    tinydict file <audio.wav> [options]   transcribe a WAV file (shows timing)
    tinydict daemon [--verbose]           listen for the hotkey ({hotkey}) and dictate
    tinydict toggle                       toggle recording in a running daemon
    tinydict quit                         stop a running daemon
    tinydict version                      print version

FILE OPTIONS:
    --lang <code>      override language (default: config, "en")
    --beam <n>         full-context beam width, 1 = greedy fastest (default: 4)
    --threads <n>      TinyASR worker threads, 0 = all CPUs (default: 0)
    --no-para          disable tinypar paragraph/line-break formatting
    --streaming        feed the audio in 50 ms chunks, as the daemon's streaming mode gets it
    --raw              print raw joined text without trimming

CONFIG:
    {config}   (optional; all keys have defaults)
    models: {models} (fetch with {get_models})
"#,
        ver = env!("CARGO_PKG_VERSION"),
        hotkey = cfg.hotkey.label(),
        config = Config::path().display(),
        models = cfg.model_dir.display(),
        get_models = paths::GET_MODELS,
    );
}

fn cmd_ipc(cmd: &str) -> i32 {
    match ipc::send_command(cmd) {
        Ok(resp) => {
            if resp == "ok" {
                0
            } else {
                eprintln!("tinydict: unexpected reply to {cmd}: {resp}");
                1
            }
        }
        Err(e) => {
            eprintln!("tinydict: {e}");
            1
        }
    }
}

fn cmd_file(args: &[String]) -> i32 {
    match file_impl(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("tinydict: {e}");
            1
        }
    }
}

fn file_impl(args: &[String]) -> Result<(), String> {
    let mut cfg = Config::load()?;
    let mut path: Option<String> = None;
    let mut raw = false;
    let mut no_para = false;
    let mut streaming = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut next = |what: &str| -> Result<String, String> {
            i += 1;
            args.get(i).cloned().ok_or_else(|| format!("{a} needs {what}"))
        };
        match a {
            "--lang" => cfg.lang = next("a language code")?,
            "--beam" => {
                let v = next("a number")?;
                cfg.beam = v.parse::<usize>().map_err(|_| format!("invalid --beam value {v:?}"))?.max(1);
            }
            "--threads" => {
                let v = next("a number")?;
                cfg.threads = v.parse::<usize>().map_err(|_| format!("invalid --threads value {v:?}"))?;
            }
            "--no-para" => no_para = true,
            "--streaming" => streaming = true,
            "--raw" => raw = true,
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s:?}")),
            s => {
                if path.is_some() {
                    return Err(format!("unexpected argument {s:?}"));
                }
                path = Some(s.to_string());
            }
        }
        i += 1;
    }
    let path = path.ok_or("missing WAV file path")?;
    if no_para {
        cfg.para.clear();
    }
    let loaded = transcribe::load_models_timed(&cfg)?;
    let w = wav::read_wav(std::path::Path::new(&path))?;
    let dur = w.samples.len() as f64 / 16000.0;
    let t = Instant::now();
    let para = transcribe::para_file(&cfg);
    // with --streaming: how long the text took after the last chunk (None: the clip was too short to stream)
    let mut after_end = None;
    let text = if streaming {
        let mut end = None;
        let chunks = w.samples.chunks(800).map(<[f32]>::to_vec).chain(std::iter::once_with(|| {
            end = Some(Instant::now());
            Vec::new()
        }));
        match transcribe::transcribe_chunks(&loaded.models, chunks, &cfg.lang, cfg.beam, para.as_deref())? {
            Some(text) => {
                after_end = end.map(|e| e.elapsed().as_secs_f64());
                text
            }
            None => transcribe::transcribe_pcm(&loaded.models, &w.samples, &cfg.lang, cfg.beam, para.as_deref())?,
        }
    } else {
        transcribe::transcribe_pcm(&loaded.models, &w.samples, &cfg.lang, cfg.beam, para.as_deref())?
    };
    let elapsed = t.elapsed().as_secs_f64();
    let shown = if raw { text } else { text.trim().to_string() };
    println!("{shown}");
    eprintln!(
        "model load  {:.3} s\ninput       {} ({:.2} s, {} Hz, {} ch -> 16 kHz mono)\ntranscribe  {:.3} s (lang {}, beam {}, threads {}) => {:.1}x realtime\noutput      {} words, {} chars",
        loaded.seconds,
        path,
        dur,
        w.orig_rate,
        w.orig_channels,
        elapsed,
        cfg.lang,
        cfg.beam,
        transcribe::thread_count(&cfg),
        if elapsed > 0.0 { dur / elapsed } else { 0.0 },
        shown.split_whitespace().count(),
        shown.chars().count(),
    );
    if streaming {
        match after_end {
            Some(s) => eprintln!("streaming   {s:.3} s from the end of the audio to the text"),
            None => eprintln!("streaming   not used (shorter than 15 s): transcribed in one go"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod fixture_tests {
    // Integration test with a real WAV is done via the CLI; unit tests live in modules.
}
