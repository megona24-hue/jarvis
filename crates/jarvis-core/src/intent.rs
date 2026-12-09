mod intentclassifier;
mod embeddingclassifier;

use std::path::PathBuf;

use crate::{commands::{self, JCommandsList, JCommand}, config, models};
use once_cell::sync::OnceCell;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::DB;

static BACKEND: OnceCell<String> = OnceCell::new();

// set when a reload fails: the classifier may not match the installed commands,
// so classification is off (fuzzy lookup only) until a reload succeeds
static RELOAD_FAILED: AtomicBool = AtomicBool::new(false);

pub async fn init(commands: &Vec<JCommandsList>) -> Result<(), String> {
    if BACKEND.get().is_some() {
        return Ok(());
    }

    let backend = DB.get().unwrap().read().intent_backend.clone();

    BACKEND.set(backend.clone()).map_err(|_| "Backend already set")?;

    match backend.as_str() {
        "none" => {
            info!("Intent recognition disabled");
        }
        "intent-classifier" => {
            info!("Initializing IntentClassifier backend.");
            intentclassifier::init(&commands).await?;
            info!("IntentClassifier backend initialized.");
        }
        // any other value is treated as a model ID for embedding classification
        model_id => {
            info!("Initializing EmbeddingClassifier with model '{}'.", model_id);
            let model = models::embedding::load(models::registry(), model_id)?;
            embeddingclassifier::init_with_model(model, &commands)?;
            info!("EmbeddingClassifier backend initialized.");
        }
    }

    Ok(())
}

// rebuild the classifier's training data from a new commands list.
// must be called after `init`; the backend itself can't be switched without a restart.
// on failure, classification is disabled until a later reload succeeds.
pub async fn reload(commands: &[JCommandsList]) -> Result<(), String> {
    let result = reload_backend(commands).await;
    match &result {
        Ok(()) => RELOAD_FAILED.store(false, Ordering::SeqCst),
        Err(e) => {
            warn!("Intent reload failed, using fuzzy matching only until the next successful reload: {}", e);
            RELOAD_FAILED.store(true, Ordering::SeqCst);
        }
    }
    result
}

async fn reload_backend(commands: &[JCommandsList]) -> Result<(), String> {
    match BACKEND.get().map(|s| s.as_str()) {
        None => Err("Intent backend not initialized".into()),
        Some("none") => Ok(()),
        Some("intent-classifier") => {
            info!("Reloading IntentClassifier training data.");
            intentclassifier::reload(commands).await
        }
        Some(_) => {
            info!("Reloading EmbeddingClassifier intent vectors.");
            embeddingclassifier::reload(commands)
        }
    }
}

pub async fn classify(text: &str) -> Option<(String, f64)> {
    if RELOAD_FAILED.load(Ordering::SeqCst) {
        return None;
    }
    match BACKEND.get()?.as_str() {
        "none" => None,
        "intent-classifier" => {
            match intentclassifier::classify(text).await {
                Ok(prediction) => {
                    let confidence = prediction.confidence.value();
                    if confidence >= config::INTENT_CLASSIFIER_MIN_CONFIDENCE {
                        Some((prediction.intent.to_string(), confidence))
                    } else {
                        None
                    }
                }
                Err(e) => {
                    error!("Intent classification error: {}", e);
                    None
                }
            }
        }
        _ => {
            match embeddingclassifier::classify(text) {
                Ok((intent_id, confidence)) => {
                    if confidence >= config::EMBEDDING_MIN_CONFIDENCE {
                        Some((intent_id, confidence))
                    } else {
                        None
                    }
                }
                Err(e) => {
                    error!("Embedding classification error: {}", e);
                    None
                }
            }
        }
    }
}

// unified command lookup by intent ID - works for all backends
pub fn get_command_by_intent<'a>(
    commands: &'a [JCommandsList],
    intent_id: &str,
) -> Option<(&'a PathBuf, &'a JCommand)> {
    if matches!(BACKEND.get().map(|s| s.as_str()), Some("none")) {
        return None;
    }
    commands::get_command_by_id(commands, intent_id)
}
