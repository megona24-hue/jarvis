// Piper voice: a VITS model exported to ONNX plus its `.onnx.json` config.
// Inference follows Piper (https://github.com/OHF-Voice/piper1-gpl) and the
// MIT-licensed piper-rs crate, on the ONNX Runtime (`ort`) Jarvis already uses.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ndarray::{Array1, Array2};
use ort::session::Session;
use ort::value::Tensor;
use parking_lot::Mutex;
use serde::Deserialize;

const PAD: &str = "_";
const BOS: &str = "^";
const EOS: &str = "$";

#[derive(Debug, Clone, Deserialize)]
pub struct VoiceConfig {
    pub audio: AudioConfig,
    #[serde(default)]
    pub espeak: EspeakConfig,
    #[serde(default)]
    pub inference: InferenceConfig,
    #[serde(default = "default_phoneme_type")]
    pub phoneme_type: String,
    #[serde(default)]
    pub num_speakers: u32,
    #[serde(default)]
    pub default_speaker_id: Option<i64>,
    pub phoneme_id_map: HashMap<String, Vec<i64>>,
    // Piper >= 1.5: pairs of vowels the voice was trained to read as one
    // phoneme (e.g. "a" + "ɪ" -> "aɪ"), with their own id in phoneme_id_map.
    #[serde(default)]
    pub vowel_clusters: Vec<Vec<String>>,
}

fn default_phoneme_type() -> String {
    "espeak".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct AudioConfig {
    pub sample_rate: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct EspeakConfig {
    pub voice: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InferenceConfig {
    #[serde(default = "d_noise_scale")]
    pub noise_scale: f32,
    #[serde(default = "d_length_scale")]
    pub length_scale: f32,
    #[serde(default = "d_noise_w")]
    pub noise_w: f32,
}

fn d_noise_scale() -> f32 { 0.667 }
fn d_length_scale() -> f32 { 1.0 }
fn d_noise_w() -> f32 { 0.8 }

impl Default for InferenceConfig {
    fn default() -> Self {
        Self { noise_scale: d_noise_scale(), length_scale: d_length_scale(), noise_w: d_noise_w() }
    }
}

impl VoiceConfig {
    pub fn from_json(json: &str) -> Result<Self, String> {
        let config: VoiceConfig =
            serde_json::from_str(json).map_err(|e| format!("bad Piper voice config: {}", e))?;
        // buffers (pauses, playback) are sized from it, so keep it sane
        if !(8_000..=96_000).contains(&config.audio.sample_rate) {
            return Err(format!("unsupported sample_rate {}", config.audio.sample_rate));
        }
        match config.phoneme_type.as_str() {
            "espeak" if config.espeak.voice.is_empty() => {
                return Err("espeak voice without espeak.voice".into())
            }
            "espeak" | "text" => {}
            other => {
                return Err(format!(
                    "phoneme_type '{}' is not supported (only espeak and text voices are)",
                    other
                ))
            }
        }
        for key in [PAD, BOS, EOS] {
            if !config.phoneme_id_map.contains_key(key) {
                return Err(format!("phoneme_id_map has no '{}'", key));
            }
        }
        Ok(config)
    }

    /// Text voices take the (NFD-normalized) characters themselves as phonemes.
    pub fn is_text(&self) -> bool {
        self.phoneme_type == "text"
    }

    /// Phoneme string (as espeak-ng gives it) -> model input ids:
    /// BOS, PAD, then each phoneme followed by PAD, then EOS.
    pub fn phoneme_ids(&self, phonemes: &str) -> Vec<i64> {
        let map = &self.phoneme_id_map;
        let clusters: HashSet<(char, char)> = self
            .vowel_clusters
            .iter()
            .filter_map(|c| {
                let mut it = c.iter().filter_map(|s| s.chars().next());
                Some((it.next()?, it.next()?))
            })
            .collect();

        let mut ids = Vec::with_capacity(phonemes.chars().count() * 2 + 3);
        ids.extend(&map[BOS]);
        ids.extend(&map[PAD]);

        let chars: Vec<char> = phonemes.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            // two-vowel cluster the voice knows as one phoneme
            if i + 1 < chars.len() && clusters.contains(&(chars[i], chars[i + 1])) {
                let joined: String = [chars[i], chars[i + 1]].iter().collect();
                if let Some(cluster_ids) = map.get(&joined) {
                    ids.extend(cluster_ids);
                    ids.extend(&map[PAD]);
                    i += 2;
                    continue;
                }
            }
            let mut buf = [0u8; 4];
            let mut lower = [0u8; 4];
            // text voices may only know lowercase letters
            let found = map.get(chars[i].encode_utf8(&mut buf) as &str).or_else(|| {
                let l = chars[i].to_lowercase().next().unwrap_or(chars[i]);
                map.get(l.encode_utf8(&mut lower) as &str)
            });
            match found {
                Some(p) => {
                    ids.extend(p);
                    ids.extend(&map[PAD]);
                }
                None => debug!("[tts] phoneme '{}' not in the voice's map, skipped", chars[i]),
            }
            i += 1;
        }

        ids.extend(&map[EOS]);
        ids
    }
}

pub struct PiperVoice {
    pub model_path: PathBuf,
    pub config: VoiceConfig,
    session: Mutex<Session>,
}

impl PiperVoice {
    /// Load `<name>.onnx` and the `<name>.onnx.json` next to it.
    pub fn load(model_path: &Path) -> Result<Self, String> {
        let config_path = config_path_for(model_path);
        let json = std::fs::read_to_string(&config_path)
            .map_err(|e| format!("can't read {}: {}", config_path.display(), e))?;
        let config = VoiceConfig::from_json(&json)?;

        let session = Session::builder()
            .map_err(|e| format!("ORT session builder error: {}", e))?
            .commit_from_file(model_path)
            .map_err(|e| format!("can't load Piper model {}: {}", model_path.display(), e))?;

        Ok(Self { model_path: model_path.to_path_buf(), config, session: Mutex::new(session) })
    }

    pub fn sample_rate(&self) -> u32 {
        self.config.audio.sample_rate
    }

    pub fn espeak_voice(&self) -> &str {
        &self.config.espeak.voice
    }

    /// Run the model on one sentence's phoneme ids. Returns mono f32 samples.
    pub fn infer(&self, ids: Vec<i64>) -> Result<Vec<f32>, String> {
        let inf = &self.config.inference;
        let len = ids.len();

        let input = Tensor::from_array(
            Array2::from_shape_vec((1, len), ids).map_err(|e| e.to_string())?,
        )
        .map_err(|e| format!("tensor: {}", e))?;
        let lengths = Tensor::from_array(Array1::from_vec(vec![len as i64]))
            .map_err(|e| format!("tensor: {}", e))?;
        let scales = Tensor::from_array(Array1::from_vec(vec![inf.noise_scale, inf.length_scale, inf.noise_w]))
            .map_err(|e| format!("tensor: {}", e))?;

        let mut session = self.session.lock();
        let outputs = if self.config.num_speakers > 1 {
            let sid = Tensor::from_array(Array1::from_vec(vec![self.config.default_speaker_id.unwrap_or(0)]))
                .map_err(|e| format!("tensor: {}", e))?;
            session.run(ort::inputs! {
                "input" => input,
                "input_lengths" => lengths,
                "scales" => scales,
                "sid" => sid,
            })
        } else {
            session.run(ort::inputs! {
                "input" => input,
                "input_lengths" => lengths,
                "scales" => scales,
            })
        }
        .map_err(|e| format!("Piper inference failed: {}", e))?;

        let (_, audio) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("bad Piper output: {}", e))?;
        Ok(audio.to_vec())
    }
}

pub fn config_path_for(model_path: &Path) -> PathBuf {
    let mut name = model_path.as_os_str().to_os_string();
    name.push(".json");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"{
        "audio": {"sample_rate": 22050},
        "espeak": {"voice": "ru"},
        "inference": {"noise_scale": 0.5, "length_scale": 1.0, "noise_w": 0.333},
        "num_speakers": 1,
        "phoneme_id_map": {"_": [0], "^": [1], "$": [2], " ": [3], "a": [14], "ɪ": [74], "p": [28], "aɪ": [161]},
        "vowel_clusters": [["a", "ɪ"]]
    }"#;

    #[test]
    fn ids_have_bos_pad_eos() {
        let c = VoiceConfig::from_json(CONFIG).unwrap();
        assert_eq!(c.phoneme_ids("pa"), vec![1, 0, 28, 0, 14, 0, 2]);
    }

    #[test]
    fn vowel_clusters_and_unknown_phonemes() {
        let c = VoiceConfig::from_json(CONFIG).unwrap();
        // "aɪ" is one phoneme, "ж" is not in the map and is skipped
        assert_eq!(c.phoneme_ids("paɪ ж"), vec![1, 0, 28, 0, 161, 0, 3, 0, 2]);
    }

    #[test]
    fn old_configs_without_inference_or_clusters_load() {
        let c = VoiceConfig::from_json(
            r#"{"audio":{"sample_rate":16000},"espeak":{"voice":"en-us"},
                "phoneme_id_map":{"_":[0],"^":[1],"$":[2]}}"#,
        )
        .unwrap();
        assert_eq!(c.inference.noise_w, 0.8);
        assert!(c.vowel_clusters.is_empty());
    }

    #[test]
    fn absurd_sample_rates_are_rejected() {
        for bad in ["0", "4000000000"] {
            let json = CONFIG.replace("22050", bad);
            assert!(VoiceConfig::from_json(&json).is_err(), "{}", bad);
        }
    }

    #[test]
    fn unknown_phoneme_types_are_rejected() {
        let json = CONFIG.replace("\"num_speakers\"", "\"phoneme_type\": \"pinyin\", \"num_speakers\"");
        assert!(VoiceConfig::from_json(&json).is_err());
    }

    #[test]
    fn text_voices_map_characters() {
        let c = VoiceConfig::from_json(
            r#"{"audio":{"sample_rate":22050},"phoneme_type":"text",
                "phoneme_id_map":{"_":[0],"^":[1],"$":[2],"д":[10],"а":[11]}}"#,
        )
        .unwrap();
        assert!(c.is_text());
        // uppercase falls back to lowercase
        assert_eq!(c.phoneme_ids("Да"), vec![1, 0, 10, 0, 11, 0, 2]);
    }
}
