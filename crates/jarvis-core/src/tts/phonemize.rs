// Text -> IPA phonemes with espeak-ng, the way Piper voices were trained.
//
// espeak_TextToPhonemes drops clause punctuation, but Piper voices use it
// for pauses and intonation. So the text is split into clauses here and the
// punctuation is put back after each clause's phonemes ("həlˈoʊ, wˈɜːld.").

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};

use parking_lot::Mutex;

// espeak-ng keeps global state (current voice, text pointer), so every call
// goes through this lock. Some(Ok) once initialized, Some(Err) if init failed.
static ESPEAK: Mutex<Option<Result<(), String>>> = Mutex::new(None);

// Set this to the folder that holds `espeak-ng-data` to override the default.
pub const DATA_DIR_ENV: &str = "PIPER_ESPEAKNG_DATA_DIRECTORY";
pub const DATA_DIR_NAME: &str = "espeak-ng-data";

fn locate_data_dir(default_dir: &Path) -> Option<PathBuf> {
    if let Ok(dir) = std::env::var(DATA_DIR_ENV) {
        let dir = PathBuf::from(dir);
        if dir.join(DATA_DIR_NAME).is_dir() {
            return Some(dir);
        }
    }
    if default_dir.join(DATA_DIR_NAME).is_dir() {
        return Some(default_dir.to_path_buf());
    }
    None
}

fn missing_data_error(data_dir: &Path) -> String {
    format!(
        "'{}' not found in {} (set {} to override)",
        DATA_DIR_NAME,
        data_dir.display(),
        DATA_DIR_ENV
    )
}

// `dir` is the folder that holds espeak-ng-data (from locate_data_dir)
fn init(dir: &Path) -> Result<(), String> {
    let dir_c = CString::new(dir.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;

    let rate = unsafe {
        espeak_rs_sys::espeak_Initialize(
            espeak_rs_sys::espeak_AUDIO_OUTPUT_AUDIO_OUTPUT_RETRIEVAL,
            0,
            dir_c.as_ptr(),
            espeak_rs_sys::espeakINITIALIZE_DONT_EXIT as i32,
        )
    };
    if rate <= 0 {
        return Err(format!("espeak-ng failed to initialize (code {}) with data in {}", rate, dir.display()));
    }

    info!("espeak-ng initialized, data: {}", dir.display());
    Ok(())
}

/// Phonemize `text` with the espeak-ng voice `voice` (e.g. "ru", "en-us").
/// Returns one phoneme string per sentence.
pub fn phonemize(text: &str, voice: &str, data_dir: &Path) -> Result<Vec<String>, String> {
    let mut state = ESPEAK.lock();
    if state.is_none() {
        // a missing data folder can be fixed without a restart, so only
        // remember the outcome once espeak_Initialize has actually run
        let dir = locate_data_dir(data_dir).ok_or_else(|| missing_data_error(data_dir))?;
        *state = Some(init(&dir));
    }
    state.as_ref().unwrap().clone()?;

    let voice_c = CString::new(voice).map_err(|_| "voice name contains a NUL byte".to_string())?;
    let res = unsafe { espeak_rs_sys::espeak_SetVoiceByName(voice_c.as_ptr()) };
    if res != espeak_rs_sys::espeak_ERROR_EE_OK {
        return Err(format!("espeak-ng has no voice '{}'", voice));
    }

    let mut sentences = Vec::new();
    for sentence in split_sentences(text) {
        let mut out = String::new();
        for (clause, punct) in split_clauses(&sentence) {
            let phonemes = clause_to_phonemes(&clause)?;
            if phonemes.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&phonemes);
            if let Some(p) = punct {
                out.push(p);
            }
        }
        if !out.is_empty() {
            sentences.push(out);
        }
    }
    Ok(sentences)
}

// One clause (no punctuation) -> phonemes. Caller holds the espeak lock.
fn clause_to_phonemes(clause: &str) -> Result<String, String> {
    let text_c = CString::new(clause).map_err(|_| "text contains a NUL byte".to_string())?;
    let mode = espeak_rs_sys::espeakINITIALIZE_PHONEME_IPA as i32;

    let mut parts: Vec<String> = Vec::new();
    // espeak advances this pointer through the text and sets it to NULL at the end
    let mut ptr: *const c_char = text_c.as_ptr();
    while !ptr.is_null() {
        let res = unsafe {
            espeak_rs_sys::espeak_TextToPhonemes(
                &mut ptr as *mut *const c_char as *mut *const c_void,
                espeak_rs_sys::espeakCHARS_UTF8 as i32,
                mode,
            )
        };
        if res.is_null() {
            break;
        }
        let part = unsafe { CStr::from_ptr(res) }.to_string_lossy();
        let part = strip_lang_switches(&part);
        let part = part.trim();
        if !part.is_empty() {
            parts.push(part.to_string());
        }
    }
    Ok(parts.join(" "))
}

// espeak marks words it reads in another language like "(en)wˈɜːld(ru)".
fn strip_lang_switches(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn is_sentence_end(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…')
}

// Split into sentences, keeping the end mark. A '.' between digits ("3.5") is not an end.
pub(crate) fn split_sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut sentences = Vec::new();
    let mut cur = String::new();

    for (i, &c) in chars.iter().enumerate() {
        if c == '\n' || c == '\r' {
            push_trimmed(&mut sentences, &mut cur);
            continue;
        }
        cur.push(c);
        if is_sentence_end(c) {
            let decimal = c == '.'
                && i > 0
                && chars[i - 1].is_ascii_digit()
                && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
            let more_marks = chars.get(i + 1).is_some_and(|&n| is_sentence_end(n));
            if !decimal && !more_marks {
                push_trimmed(&mut sentences, &mut cur);
            }
        }
    }
    push_trimmed(&mut sentences, &mut cur);
    sentences
}

fn push_trimmed(out: &mut Vec<String>, cur: &mut String) {
    let s = cur.trim();
    if !s.is_empty() {
        out.push(s.to_string());
    }
    cur.clear();
}

// Split a sentence into clauses and the punctuation that ended each one
// (normalized to a mark Piper voices know).
pub(crate) fn split_clauses(sentence: &str) -> Vec<(String, Option<char>)> {
    let chars: Vec<char> = sentence.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();

    for (i, &c) in chars.iter().enumerate() {
        let mark = match c {
            // "1,000": a comma between digits is a thousands separator, not a pause
            ',' if i > 0
                && chars[i - 1].is_ascii_digit()
                && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()) => None,
            ',' | ';' | ':' | '—' | '–' => Some(if c == ';' || c == ':' { c } else { ',' }),
            '.' | '…' => {
                let decimal = c == '.'
                    && i > 0
                    && chars[i - 1].is_ascii_digit()
                    && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
                if decimal { None } else { Some('.') }
            }
            '!' | '?' => Some(c),
            _ => None,
        };
        match mark {
            Some(m) => {
                let clause = cur.trim().to_string();
                if !clause.is_empty() {
                    out.push((clause, Some(m)));
                } else if let Some(last) = out.last_mut() {
                    // "?!" or "..." -> keep the last mark
                    last.1 = Some(m);
                }
                cur.clear();
            }
            None => cur.push(c),
        }
    }
    let clause = cur.trim().to_string();
    if !clause.is_empty() {
        out.push((clause, None));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_split_on_end_marks() {
        assert_eq!(
            split_sentences("Привет. Как дела?! Сейчас 3.5 градуса\nпока"),
            vec!["Привет.", "Как дела?!", "Сейчас 3.5 градуса", "пока"]
        );
    }

    #[test]
    fn clauses_keep_punctuation() {
        assert_eq!(
            split_clauses("Привет, я Джарвис — твой помощник!"),
            vec![
                ("Привет".to_string(), Some(',')),
                ("я Джарвис".to_string(), Some(',')),
                ("твой помощник".to_string(), Some('!')),
            ]
        );
        assert_eq!(split_clauses("Что?!"), vec![("Что".to_string(), Some('!'))]);
        assert_eq!(split_clauses("без точки"), vec![("без точки".to_string(), None)]);
        assert_eq!(
            split_clauses("1,000 users, 3.5 km"),
            vec![("1,000 users".to_string(), Some(',')), ("3.5 km".to_string(), None)]
        );
    }

    #[test]
    fn lang_switch_markers_are_removed() {
        assert_eq!(strip_lang_switches("(en)wˈɜːld(ru) prʲivʲˈet"), "wˈɜːld prʲivʲˈet");
    }
}
