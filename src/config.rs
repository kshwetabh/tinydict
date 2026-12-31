//! Configuration: `~/.config/tinydict/config.toml` (simple `key = value` lines).
//! Missing file = built-in defaults tuned for this laptop.

use std::path::PathBuf;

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
    /// Worker threads for TinyASR; 0 = all logical CPUs.
    pub threads: usize,
    /// Beam width of the full-context pass (1 = greedy/fastest).
    pub beam: usize,
    /// `toggle` (default) or `hold` (push-to-talk).
    pub mode: Mode,
    /// Delay between synthetic keystrokes when typing (`xdotool type --delay`).
    pub type_delay_ms: u32,
    /// Desktop notifications on listen/error.
    pub notify: bool,
    /// On-screen floating recording indicator (pulsing dot + waveform pill).
    pub hud: bool,
    /// PulseAudio/PipeWire source name for `parec` ("" = default source).
    pub source: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            lang: "en".into(),
            model: "en-ru-uk".into(),
            model_dir: expand_tilde("~/.local/share/tinyasr/models"),
            vad: "silero_vad.onnx".into(),
            para: "tinypar.tpar".into(),
            threads: 0,
            beam: 4,
            mode: Mode::Toggle,
            type_delay_ms: 2,
            notify: true,
            hud: true,
            source: String::new(),
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        let base = match std::env::var_os("XDG_CONFIG_HOME") {
            Some(x) if !x.is_empty() => PathBuf::from(x),
            _ => expand_tilde("~/.config"),
        };
        base.join("tinydict").join("config.toml")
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

pub fn expand_tilde(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    if s == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    }
    PathBuf::from(s)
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
        assert_eq!(c.type_delay_ms, 5);
        assert_eq!(c.source, "@DEFAULT_SOURCE@");
        assert_eq!(c.beam, 4);
        assert_eq!(c.model, "en-ru-uk");
    }

    #[test]
    fn rejects_typos() {
        assert!(Config::parse("lagn = \"en\"").is_err());
        assert!(Config::parse("mode = sideways").is_err());
        assert!(Config::parse("threads = many").is_err());
        assert!(Config::parse("junk").is_err());
    }
}
