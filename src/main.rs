//! tinydict — Ctrl+Space voice dictation for this X11/XFCE laptop, powered by TinyASR.

mod audio;
mod config;
mod daemon;
mod hotkey;
mod hud;
mod inject;
mod ipc;
mod log;
mod msg;
mod notify;
mod transcribe;
mod wav;

use std::time::Instant;

use config::Config;

fn main() {
    // Keep the heap compact: model loading and transcriber scratch buffers otherwise leave
    // multiple glibc arenas' worth of freed pages mapped in the long-lived daemon.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
    }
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
    println!(
        r#"tinydict {ver} — offline voice dictation for X11 (TinyASR)

USAGE:
    tinydict file <audio.wav> [options]   transcribe a WAV file (shows timing)
    tinydict daemon [--verbose]           listen for Ctrl+Space and dictate
    tinydict toggle                       toggle recording in a running daemon
    tinydict quit                         stop a running daemon
    tinydict version                      print version

FILE OPTIONS:
    --lang <code>      override language (default: config, "en")
    --beam <n>         full-context beam width, 1 = greedy fastest (default: 4)
    --threads <n>      TinyASR worker threads, 0 = all CPUs (default: 0)
    --no-para          disable tinypar paragraph/line-break formatting
    --raw              print raw joined text without trimming

CONFIG:
    ~/.config/tinydict/config.toml   (optional; all keys have defaults)
    models: ~/.local/share/tinyasr/models/ (fetch with scripts/get-models.sh)
"#,
        ver = env!("CARGO_PKG_VERSION")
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
    let text = transcribe::transcribe_pcm(&loaded.models, &w.samples, &cfg.lang, cfg.beam, para.as_deref())?;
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
        if cfg.threads == 0 { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) } else { cfg.threads },
        if elapsed > 0.0 { dur / elapsed } else { 0.0 },
        shown.split_whitespace().count(),
        shown.chars().count(),
    );
    Ok(())
}

#[cfg(test)]
mod fixture_tests {
    // Integration test with a real WAV is done via the CLI; unit tests live in modules.
}
