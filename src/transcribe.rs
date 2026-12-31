//! Thin wrappers around the vendored TinyASR crate.

use std::time::Instant;

use tinyasr::{Models, Transcription, Word};

use crate::config::Config;

/// Load the `.tzf` recognizer, Silero VAD and optional tinypar model; apply thread count.
pub fn load_models(cfg: &Config) -> Result<Models, String> {
    let asr = cfg.model_dir.join(format!("{}.tzf", cfg.model));
    let vad = cfg.model_dir.join(&cfg.vad);
    if !asr.is_file() {
        return Err(format!(
            "model not found: {}\n  run scripts/get-models.sh to download it",
            asr.display()
        ));
    }
    if !vad.is_file() {
        return Err(format!(
            "VAD model not found: {}\n  run scripts/get-models.sh to download it",
            vad.display()
        ));
    }
    let mut models = Models::load_file(&asr, &vad).map_err(|e| format!("failed to load models: {e}"))?;
    // The paragraph model is loaded lazily only for long recordings (see transcribe_pcm).
    models.retain_lang(&cfg.lang)?;
    let threads = if cfg.threads == 0 {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
    } else {
        cfg.threads
    };
    if threads > 1 {
        models.set_threads(threads);
    }
    release_memory();
    Ok(models)
}

/// Return freed allocator pages to the OS (keeps the resident set of the long-lived daemon flat
/// after model load and after each dictation).
#[cfg(target_os = "linux")]
pub fn release_memory() {
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn release_memory() {}

/// The configured tinypar file, if present on disk.
pub fn para_file(cfg: &Config) -> Option<std::path::PathBuf> {
    if cfg.para.is_empty() {
        return None;
    }
    let p = cfg.model_dir.join(&cfg.para);
    p.is_file().then_some(p)
}

/// Join TinyASR words into text, honouring the `join` flag (no space for joined units).
pub fn join_words(words: &[Word]) -> String {
    let mut out = String::new();
    for w in words {
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out
}

/// Recordings at least this long may produce enough text for tinypar paragraph breaks (the model's own
/// minimum is 300 characters, roughly 20 s of speech); shorter dictations skip loading the 4 MiB model.
const PARA_MIN_AUDIO_SECS: f32 = 15.0;

/// Full-context (file) transcription of 16 kHz mono f32 PCM. Returns the joined text.
/// `para`: optional tinypar model path, loaded on first long-enough transcription.
pub fn transcribe_pcm(models: &Models, pcm: &[f32], lang: &str, beam: usize, para: Option<&std::path::Path>) -> Result<String, String> {
    if pcm.len() as f32 / 16000.0 >= PARA_MIN_AUDIO_SECS {
        if let Some(p) = para {
            models.ensure_para_file(p).map_err(|e| format!("failed to load {}: {e}", p.display()))?;
        }
    }
    let mut tr = Transcription::new(models, lang, beam)?;
    tr.push(pcm);
    tr.finish();
    let mut all: Vec<Word> = Vec::new();
    for mut piece in tr {
        all.append(&mut piece);
    }
    let text = join_words(&all).trim().to_string();
    drop(all);
    release_memory();
    Ok(text)
}

pub struct Loaded {
    pub models: Models,
    pub seconds: f64,
}

pub fn load_models_timed(cfg: &Config) -> Result<Loaded, String> {
    let t = Instant::now();
    let models = load_models(cfg)?;
    Ok(Loaded { models, seconds: t.elapsed().as_secs_f64() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, join: bool) -> Word {
        Word { text: text.into(), start: 0.0, end: 0.0, join }
    }

    #[test]
    fn joins_with_join_flags() {
        // tinypar sets join=true on the word following an inserted "\n" / "\n\n" word.
        let words = vec![w("Hello", false), w("world", false), w("\n", true), w("line", true), w("two", false)];
        assert_eq!(join_words(&words), "Hello world\nline two");
    }

    #[test]
    fn joins_cjk_like_units() {
        let words = vec![w("hello", false), w("你", false), w("好", true)];
        assert_eq!(join_words(&words), "hello 你好");
    }
}
