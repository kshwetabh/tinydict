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
    if !cfg.para.is_empty() {
        let p = cfg.model_dir.join(&cfg.para);
        if p.is_file() {
            models.set_para_file(Some(&p)).map_err(|e| format!("failed to load {}: {e}", p.display()))?;
        }
    }
    let threads = if cfg.threads == 0 {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
    } else {
        cfg.threads
    };
    if threads > 1 {
        models.set_threads(threads);
    }
    Ok(models)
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

/// Full-context (file) transcription of 16 kHz mono f32 PCM. Returns the joined text.
pub fn transcribe_pcm(models: &Models, pcm: &[f32], lang: &str, beam: usize) -> Result<String, String> {
    let mut tr = Transcription::new(models, lang, beam)?;
    tr.push(pcm);
    tr.finish();
    let mut all: Vec<Word> = Vec::new();
    for mut piece in tr {
        all.append(&mut piece);
    }
    Ok(join_words(&all).trim().to_string())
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
