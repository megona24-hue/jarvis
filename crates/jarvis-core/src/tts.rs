// Offline text-to-speech: Piper voices (VITS models in ONNX) with espeak-ng
// phonemes, run on the same ONNX Runtime as the intent and slot models.
//
// Layout (next to the exe):
//   resources/tts/espeak-ng-data/        espeak-ng's dictionaries
//   resources/tts/<lang>/<voice>.onnx    a Piper voice for a Jarvis language (ru, ua, en)
//   resources/tts/<lang>/<voice>.onnx.json
// The first voice (by file name) in a language folder is used.

mod numbers;
mod phonemize;
mod piper;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;

pub use piper::{PiperVoice, VoiceConfig};

use crate::{audio, config, i18n, APP_DIR};

// silence between sentences
const SENTENCE_PAUSE_SECS: f32 = 0.15;
// longest text one say() call speaks (longer text is cut, with a warning)
const MAX_TEXT_CHARS: usize = 600;
// phrases waiting to be spoken; say() returns false when the queue is full
const MAX_QUEUED: usize = 8;

pub struct Speech {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl Speech {
    pub fn duration(&self) -> Duration {
        Duration::from_secs_f32(self.samples.len() as f32 / self.sample_rate.max(1) as f32)
    }
}

// lang -> loaded voice
static VOICES: Lazy<Mutex<HashMap<String, Arc<PiperVoice>>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static WORKER: OnceCell<Mutex<mpsc::SyncSender<Job>>> = OnceCell::new();

// bumped by cancel_pending(); queued phrases from an older generation are dropped
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

enum Job {
    Say { text: String, lang: String, generation: u64 },
    Preload { lang: String },
}

pub fn tts_dir() -> PathBuf {
    APP_DIR.join(config::TTS_PATH)
}

/// The Piper model for a language, if one is installed.
pub fn find_voice_model(lang: &str) -> Option<PathBuf> {
    find_voice_model_in(&tts_dir(), lang)
}

// A language is a folder name under resources/tts, so it must be a plain
// code like "ru" or "en": this keeps Lua callers from pointing it elsewhere.
fn is_lang_code(lang: &str) -> bool {
    (2..=3).contains(&lang.len()) && lang.bytes().all(|b| b.is_ascii_lowercase())
}

fn find_voice_model_in(dir: &Path, lang: &str) -> Option<PathBuf> {
    if !is_lang_code(lang) {
        return None;
    }
    let mut models: Vec<PathBuf> = std::fs::read_dir(dir.join(lang))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("onnx")))
        .filter(|p| piper::config_path_for(p).is_file())
        .collect();
    models.sort();
    models.into_iter().next()
}

/// Whether Jarvis can speak in this language (a voice is installed).
pub fn is_available(lang: &str) -> bool {
    find_voice_model(lang).is_some()
}

fn voice_for(lang: &str) -> Result<Arc<PiperVoice>, String> {
    if let Some(v) = VOICES.lock().get(lang) {
        return Ok(v.clone());
    }
    let model = find_voice_model(lang)
        .ok_or_else(|| format!("no TTS voice for '{}' in {}", lang, tts_dir().join(lang).display()))?;
    info!("[tts] loading voice {}", model.display());
    let voice = Arc::new(PiperVoice::load(&model)?);
    VOICES.lock().insert(lang.to_string(), voice.clone());
    Ok(voice)
}

/// Turn text into audio with the language's voice. Blocking (runs the model).
pub fn synthesize(text: &str, lang: &str) -> Result<Speech, String> {
    let voice = voice_for(lang)?;
    synthesize_with(&voice, text, lang, &tts_dir())
}

/// `lang` is the Jarvis language of the text ("ru", "ua", "en").
pub fn synthesize_with(voice: &PiperVoice, text: &str, lang: &str, espeak_data_dir: &Path) -> Result<Speech, String> {
    let sample_rate = voice.sample_rate();
    let pause = vec![0.0f32; (SENTENCE_PAUSE_SECS * sample_rate as f32) as usize];

    let mut samples = Vec::new();
    for sentence in to_phonemes(voice, text, lang, espeak_data_dir)? {
        debug!("[tts] phonemes: {}", sentence);
        let mut audio = voice.infer(voice.config.phoneme_ids(&sentence))?;
        normalize(&mut audio);
        if !samples.is_empty() {
            samples.extend_from_slice(&pause);
        }
        samples.extend(audio);
    }
    Ok(Speech { samples, sample_rate })
}

// espeak voices: IPA from espeak-ng. Text voices: the characters themselves
// (NFD, so "й" is "и" + breve), one entry per sentence either way.
fn to_phonemes(voice: &PiperVoice, text: &str, lang: &str, espeak_data_dir: &Path) -> Result<Vec<String>, String> {
    if voice.config.is_text() {
        use unicode_normalization::UnicodeNormalization;
        // text voices can't read digits: spell numbers out first
        let text = if lang == "ua" { numbers::expand_uk(text) } else { text.to_string() };
        Ok(phonemize::split_sentences(&text).iter().map(|s| s.nfd().collect()).collect())
    } else {
        phonemize::phonemize(text, voice.espeak_voice(), espeak_data_dir)
    }
}

// Scale to a steady peak level, like Piper does, so every sentence is as loud.
fn normalize(samples: &mut [f32]) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let gain = 0.9 / peak.max(0.01);
    for s in samples.iter_mut() {
        *s = (*s * gain).clamp(-1.0, 1.0);
    }
}

/// Start the speech thread and load the current language's voice in the
/// background, so the first phrase isn't delayed. Safe to call more than once.
pub fn init() {
    let lang = i18n::get_language();
    if is_available(&lang) {
        send(Job::Preload { lang });
    } else {
        info!("[tts] no voice installed for '{}' (looked in {})", lang, tts_dir().join(&lang).display());
    }
}

/// Say `text` in the current language. Returns false if no voice is installed.
/// Non-blocking: phrases are queued and spoken one after another.
pub fn say(text: &str) -> bool {
    say_lang(text, &i18n::get_language())
}

/// Say `text` with the voice for `lang` ("ru", "ua", "en").
pub fn say_lang(text: &str, lang: &str) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    if !is_available(lang) {
        warn!("[tts] can't speak: no voice for '{}'", lang);
        return false;
    }
    let text: String = if text.chars().count() > MAX_TEXT_CHARS {
        warn!("[tts] text is longer than {} characters, speaking only the start", MAX_TEXT_CHARS);
        text.chars().take(MAX_TEXT_CHARS).collect()
    } else {
        text.to_string()
    };
    let generation = GENERATION.load(std::sync::atomic::Ordering::SeqCst);
    send(Job::Say { text, lang: lang.to_string(), generation })
}

/// Drop every phrase still waiting to be spoken (e.g. after the commands
/// were reloaded, so an old command's text isn't heard after it's gone).
/// A phrase already playing finishes.
pub fn cancel_pending() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

fn send(job: Job) -> bool {
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(MAX_QUEUED);
        std::thread::Builder::new()
            .name("jarvis-tts".into())
            .spawn(move || worker(rx))
            .expect("failed to spawn TTS thread");
        Mutex::new(tx)
    });
    match tx.lock().try_send(job) {
        Ok(()) => true,
        Err(mpsc::TrySendError::Full(_)) => {
            warn!("[tts] {} phrases already waiting, dropping this one", MAX_QUEUED);
            false
        }
        Err(mpsc::TrySendError::Disconnected(_)) => false,
    }
}

fn worker(rx: mpsc::Receiver<Job>) {
    for job in rx {
        match job {
            Job::Preload { lang } => {
                if let Err(e) = voice_for(&lang) {
                    warn!("[tts] {}", e);
                }
            }
            Job::Say { generation, .. }
                if generation != GENERATION.load(std::sync::atomic::Ordering::SeqCst) =>
            {
                debug!("[tts] dropping a phrase queued before cancel_pending()");
            }
            Job::Say { text, lang, .. } => {
                let started = std::time::Instant::now();
                match synthesize(&text, &lang) {
                    Ok(speech) if !speech.samples.is_empty() => {
                        // the text itself only at debug level: it may be private
                        debug!("[tts] saying: {}", text);
                        info!(
                            "[tts] {} chars -> {:.1}s of audio in {} ms",
                            text.chars().count(),
                            speech.duration().as_secs_f32(),
                            started.elapsed().as_millis()
                        );
                        let length = speech.duration();
                        audio::play_samples(speech.samples, speech.sample_rate);
                        // wait until it's done so queued phrases don't talk over each other
                        std::thread::sleep(length);
                    }
                    Ok(_) => {}
                    Err(e) => warn!("[tts] speech failed: {}", e),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_first_model_with_config() {
        let dir = tempfile::tempdir().unwrap();
        let ru = dir.path().join("ru");
        std::fs::create_dir_all(&ru).unwrap();
        // b has a config, a doesn't: a is ignored
        std::fs::write(ru.join("a.onnx"), b"").unwrap();
        std::fs::write(ru.join("b.onnx"), b"").unwrap();
        std::fs::write(ru.join("b.onnx.json"), b"{}").unwrap();
        assert_eq!(find_voice_model_in(dir.path(), "ru"), Some(ru.join("b.onnx")));
        assert_eq!(find_voice_model_in(dir.path(), "en"), None);
    }

    #[test]
    fn lang_must_be_a_plain_code() {
        let dir = tempfile::tempdir().unwrap();
        let evil = dir.path().join("x");
        std::fs::create_dir_all(&evil).unwrap();
        std::fs::write(evil.join("v.onnx"), b"").unwrap();
        std::fs::write(evil.join("v.onnx.json"), b"{}").unwrap();
        let tts = dir.path().join("tts");
        std::fs::create_dir_all(&tts).unwrap();
        assert_eq!(find_voice_model_in(&tts, "../x"), None);
        assert_eq!(find_voice_model_in(dir.path(), "x"), None); // too short
        assert!(is_lang_code("ru") && is_lang_code("ua") && !is_lang_code("RU") && !is_lang_code(".."));
    }

    #[test]
    fn normalize_scales_to_peak() {
        let mut s = vec![0.1, -0.2, 0.05];
        normalize(&mut s);
        assert!((s[1] + 0.9).abs() < 1e-6);
        assert!((s[0] - 0.45).abs() < 1e-6);
    }

    // End-to-end with a real voice. Runs only when JARVIS_TTS_TEST_DIR points
    // to a folder laid out like resources/tts (espeak-ng-data + <lang>/<voice>.onnx).
    #[test]
    fn synthesizes_with_installed_voices() {
        let Ok(dir) = std::env::var("JARVIS_TTS_TEST_DIR") else {
            eprintln!("JARVIS_TTS_TEST_DIR not set, skipping");
            return;
        };
        let dir = PathBuf::from(dir);
        let mut tested = 0;
        for (lang, text) in [
            ("ru", "Привет! Я Джарвис, сейчас десять часов."),
            ("ua", "Добрий день! Я Джарвіс, зараз +15 градусів."),
            ("en", "Hello, I am Jarvis. It is ten o'clock."),
        ] {
            let Some(model) = find_voice_model_in(&dir, lang) else { continue };
            let voice = PiperVoice::load(&model).unwrap();
            let phonemes = to_phonemes(&voice, text, lang, &dir).unwrap();
            eprintln!("{}: {:?}", lang, phonemes);
            assert_eq!(phonemes.len(), 2, "{}: expected two sentences", lang);
            if voice.config.is_text() {
                assert!(!phonemes.concat().chars().any(|c| c.is_ascii_digit()), "{}: digits left unspoken", lang);
            }
            assert!(phonemes[1].contains(", ") || phonemes[0].contains(", "), "{}: lost the comma", lang);
            let speech = synthesize_with(&voice, text, lang, &dir).unwrap();
            let secs = speech.duration().as_secs_f32();
            eprintln!("{}: {:.2}s from {}", lang, secs, model.display());
            assert!(secs > 0.5 && secs < 15.0, "{}: unexpected length {}s", lang, secs);
            assert!(speech.samples.iter().any(|s| s.abs() > 0.1), "{}: silent output", lang);
            tested += 1;
        }
        assert!(tested > 0, "no voices found in {}", dir.display());
    }
}
