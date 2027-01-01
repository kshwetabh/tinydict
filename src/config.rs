//! Configuration: `~/.config/tinydict/config.toml` (`%APPDATA%\tinydict\config.toml` on
//! Windows), simple `key = value` lines.
//! Missing file = built-in defaults tuned for this laptop.

use std::path::PathBuf;

use crate::paths::expand_tilde;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Tap Ctrl+Space to start, tap again to stop and transcribe.
    Toggle,
    /// Hold Ctrl+Space while speaking, release to transcribe.
    Hold,
}

impl Mode {
    fn parse(s: &str) -> Option<Mode> {
        match s.to_ascii_lowercase().as_str() {
            "toggle" => Some(Mode::Toggle),
            "hold" | "ptt" | "push-to-talk" => Some(Mode::Hold),
            _ => None,
        }
    }
}

/// How the transcript is put into the focused window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Insert {
    /// Synthetic keystrokes, one character at a time.
    Type,
    /// Clipboard paste (Ctrl+V); the previous clipboard text is put back. Windows only.
    Paste,
}

impl Insert {
    fn parse(s: &str) -> Result<Insert, String> {
        match s.to_ascii_lowercase().as_str() {
            "type" => Ok(Insert::Type),
            "paste" if cfg!(windows) => Ok(Insert::Paste),
            "paste" => Err("paste is only available on Windows".into()),
            other => Err(format!("expected type or paste, got {other:?}")),
        }
    }
}

/// The non-modifier key of the hotkey.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Space,
    /// `b'A'..=b'Z'` or `b'0'..=b'9'`.
    Char(u8),
    /// F1..F24.
    F(u8),
}

/// The global dictation hotkey, e.g. `ctrl+alt+space`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Super / Windows key.
    pub sup: bool,
    pub key: Key,
}

impl Hotkey {
    pub fn parse(s: &str) -> Result<Hotkey, String> {
        let mut h = Hotkey { ctrl: false, alt: false, shift: false, sup: false, key: Key::Space };
        let mut key = None;
        for part in s.split('+').map(|p| p.trim().to_ascii_lowercase()) {
            let k = match part.as_str() {
                "ctrl" | "control" => {
                    h.ctrl = true;
                    continue;
                }
                "alt" => {
                    h.alt = true;
                    continue;
                }
                "shift" => {
                    h.shift = true;
                    continue;
                }
                "super" | "win" | "meta" => {
                    h.sup = true;
                    continue;
                }
                "space" => Key::Space,
                p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => Key::Char(p.as_bytes()[0].to_ascii_uppercase()),
                p => match p.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                    Some(n) if (1..=24).contains(&n) => Key::F(n),
                    _ => return Err(format!("unknown key {p:?} (use ctrl, alt, shift, super, space, a-z, 0-9, f1-f24)")),
                },
            };
            if key.replace(k).is_some() {
                return Err("more than one non-modifier key".into());
            }
        }
        h.key = key.ok_or("no key after the modifiers")?;
        if !(h.ctrl || h.alt || h.shift || h.sup) && !matches!(h.key, Key::F(_)) {
            return Err("needs at least one of ctrl, alt, shift, super".into());
        }
        Ok(h)
    }

    /// Human-readable form, e.g. `Ctrl+Alt+Space`.
    pub fn label(&self) -> String {
        let mut out = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+"), (self.sup, if cfg!(windows) { "Win+" } else { "Super+" })] {
            if on {
                out.push_str(name);
            }
        }
        match self.key {
            Key::Space => out.push_str("Space"),
            Key::Char(c) => out.push(c as char),
            Key::F(n) => out.push_str(&format!("F{n}")),
        }
        out
    }
}

/// Ctrl+Space is the editor autocomplete shortcut on Windows, so the default differs there.
const DEFAULT_HOTKEY: &str = if cfg!(windows) { "ctrl+alt+space" } else { "ctrl+space" };

#[derive(Clone, Debug)]
pub struct Config {
    /// One TinyASR language code the loaded model supports ("en", "ru", "uk").
    pub lang: String,
    /// Model pack name inside `model_dir`: `<model>.tzf`.
    pub model: String,
    /// Directory holding the unpacked model files.
    pub model_dir: PathBuf,
    /// Silero VAD ONNX file inside `model_dir`.
    pub vad: String,
    /// Optional paragraph model inside `model_dir` ("" disables).
    pub para: String,
    /// Worker threads for TinyASR; 0 = all logical CPUs (on Windows: those of the performance cores).
    pub threads: usize,
    /// Beam width of the full-context pass (1 = greedy/fastest).
    pub beam: usize,
    /// `toggle` (default) or `hold` (push-to-talk).
    pub mode: Mode,
    /// Transcribe long recordings while they are still being made (the default on Windows).
    pub streaming: bool,
    /// Global hotkey that starts/stops dictation.
    pub hotkey: Hotkey,
    /// `type` or `paste` (the default on Windows).
    pub insert: Insert,
    /// Delay between synthetic keystrokes when typing (`xdotool type --delay`).
    pub type_delay_ms: u32,
    /// Desktop notifications on listen/error.
    pub notify: bool,
    /// On-screen floating recording indicator (pulsing dot + waveform pill).
    pub hud: bool,
    /// PulseAudio/PipeWire source name for `parec`; on Windows part of a recording device's
    /// name ("" = default source).
    pub source: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            lang: "en".into(),
            model: "en-ru-uk".into(),
            model_dir: crate::paths::default_model_dir(),
            vad: "silero_vad.onnx".into(),
            para: "tinypar.tpar".into(),
            // on the Windows machine 4 threads on the performance cores are the fastest (BENCH.md)
            threads: if cfg!(windows) { 4 } else { 0 },
            beam: 4,
            mode: Mode::Toggle,
            streaming: cfg!(windows),
            hotkey: Hotkey::parse(DEFAULT_HOTKEY).expect("default hotkey"),
            insert: if cfg!(windows) { Insert::Paste } else { Insert::Type },
            type_delay_ms: 2,
            notify: true,
            hud: true,
            source: String::new(),
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        crate::paths::config_file()
    }

    pub fn load() -> Result<Config, String> {
        let p = Self::path();
        match std::fs::read_to_string(&p) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("cannot read {}: {e}", p.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let mut c = Config::default();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('[') {
                continue;
            }
            let lineno = i + 1;
            let (key, val) = line
                .split_once('=')
                .ok_or_else(|| format!("line {lineno}: expected `key = value`"))?;
            let key = key.trim();
            let mut val = val.trim();
            if val.len() >= 2 && ((val.starts_with('"') && val.ends_with('"')) || (val.starts_with('\'') && val.ends_with('\''))) {
                val = &val[1..val.len() - 1];
            }
            let uint = |what: &str| -> Result<usize, String> {
                val.parse::<usize>().map_err(|_| format!("line {lineno}: {key}: expected {what}, got {val:?}"))
            };
            match key {
                "lang" => c.lang = val.to_string(),
                "model" => c.model = val.to_string(),
                "model_dir" => c.model_dir = expand_tilde(val),
                "vad" => c.vad = val.to_string(),
                "para" => c.para = val.to_string(),
                "threads" => c.threads = uint("a non-negative integer")?,
                "beam" => c.beam = uint("a non-negative integer")?.max(1),
                "mode" => c.mode = Mode::parse(val).ok_or_else(|| format!("line {lineno}: mode: expected toggle or hold, got {val:?}"))?,
                "streaming" => c.streaming = parse_bool(val, lineno, key)?,
                "hotkey" => c.hotkey = Hotkey::parse(val).map_err(|e| format!("line {lineno}: hotkey: {e}"))?,
                "insert" => c.insert = Insert::parse(val).map_err(|e| format!("line {lineno}: insert: {e}"))?,
                "type_delay_ms" => c.type_delay_ms = uint("a non-negative integer")? as u32,
                "notify" => c.notify = parse_bool(val, lineno, key)?,
                "hud" => c.hud = parse_bool(val, lineno, key)?,
                "source" => c.source = val.to_string(),
                other => return Err(format!("line {lineno}: unknown key {other:?}")),
            }
        }
        Ok(c)
    }
}

fn parse_bool(val: &str, lineno: usize, key: &str) -> Result<bool, String> {
    match val.to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" | "on" => Ok(true),
        "false" | "no" | "0" | "off" => Ok(false),
        _ => Err(format!("line {lineno}: {key}: expected true or false, got {val:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_overrides() {
        let c = Config::parse(
            r#"
            # comment
            lang = "ru"
            threads = 4
            mode = hold
            notify = false
            hud = false
            streaming = on
            type_delay_ms = 5
            source = "@DEFAULT_SOURCE@"
            "#,
        )
        .unwrap();
        assert_eq!(c.lang, "ru");
        assert_eq!(c.threads, 4);
        assert_eq!(c.mode, Mode::Hold);
        assert!(!c.notify);
        assert!(!c.hud);
        assert!(c.streaming);
        assert_eq!(Config::default().streaming, cfg!(windows));
        assert_eq!(c.type_delay_ms, 5);
        assert_eq!(c.source, "@DEFAULT_SOURCE@");
        assert_eq!(c.beam, 4);
        assert_eq!(c.model, "en-ru-uk");
    }

    #[test]
    fn parses_hotkeys() {
        let h = Hotkey::parse("Ctrl + Alt+space").unwrap();
        assert_eq!(h, Hotkey { ctrl: true, alt: true, shift: false, sup: false, key: Key::Space });
        assert_eq!(h.label(), "Ctrl+Alt+Space");
        assert_eq!(Hotkey::parse("shift+d").unwrap().key, Key::Char(b'D'));
        assert_eq!(Hotkey::parse("f9").unwrap().label(), "F9");
        assert_eq!(Config::parse("hotkey = \"ctrl+shift+f12\"").unwrap().hotkey.label(), "Ctrl+Shift+F12");
        for bad in ["", "ctrl", "space", "ctrl+a+b", "ctrl+f25", "ctrl+enter"] {
            assert!(Hotkey::parse(bad).is_err(), "{bad:?} should be rejected");
        }
        assert!(Config::parse("hotkey = d").is_err());
    }

    #[test]
    fn parses_insert_mode() {
        assert_eq!(Config::parse("insert = type").unwrap().insert, Insert::Type);
        assert_eq!(Config::parse("insert = paste").map(|c| c.insert).ok(), if cfg!(windows) { Some(Insert::Paste) } else { None });
        assert!(Config::parse("insert = shout").is_err());
    }

    #[test]
    fn rejects_typos() {
        assert!(Config::parse("lagn = \"en\"").is_err());
        assert!(Config::parse("mode = sideways").is_err());
        assert!(Config::parse("threads = many").is_err());
        assert!(Config::parse("junk").is_err());
    }
}
