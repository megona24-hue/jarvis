// Audio Lua API: something sound related, apparently :3

use mlua::{Lua, Table};
use crate::voices::{self, Reaction};

pub fn register(lua: &Lua, jarvis: &Table) -> mlua::Result<()> {
    let audio = lua.create_table()?;
    
    // jarvis.audio.play(reaction)
    // reactions: "ok", "reply", "greet", "not_found", "error", "goodbye", "thanks"
    let play_fn = lua.create_function(|_, reaction: String| {
        let reaction_enum = match reaction.to_lowercase().as_str() {
            "ok" => Reaction::Ok,
            "reply" => Reaction::Reply,
            "greet" => Reaction::Greet,
            "not_found" => Reaction::NotFound,
            "error" => Reaction::Error,
            "goodbye" => Reaction::Goodbye,
            "thanks" => Reaction::Thanks,
            // "joke" => Reaction::Joke, NO PUN INTENDED :3
            _ => {
                log::warn!("[Lua] Unknown reaction: {}", reaction);
                return Ok(false);
            }
        };
         
        voices::play(reaction_enum);
        Ok(true)
    })?;
    audio.set("play", play_fn)?;
    
    // jarvis.audio.play_ok()
    let play_ok_fn = lua.create_function(|_, ()| {
        voices::play_ok();
        Ok(())
    })?;
    audio.set("play_ok", play_ok_fn)?;
    
    // jarvis.audio.play_reply()
    let play_reply_fn = lua.create_function(|_, ()| {
        voices::play_reply();
        Ok(())
    })?;
    audio.set("play_reply", play_reply_fn)?;
    
    // jarvis.audio.play_error()
    let play_error_fn = lua.create_function(|_, ()| {
        voices::play_error();
        Ok(())
    })?;
    audio.set("play_error", play_error_fn)?;
    
    // jarvis.audio.play_not_found()
    let play_not_found_fn = lua.create_function(|_, ()| {
        voices::play_not_found();
        Ok(())
    })?;
    audio.set("play_not_found", play_not_found_fn)?;
    
    // jarvis.audio.play_greet()
    let play_greet_fn = lua.create_function(|_, ()| {
        voices::play_greet();
        Ok(())
    })?;
    audio.set("play_greet", play_greet_fn)?;
    
    // jarvis.audio.play_goodbye()
    let play_goodbye_fn = lua.create_function(|_, ()| {
        voices::play_goodbye();
        Ok(())
    })?;
    audio.set("play_goodbye", play_goodbye_fn)?;
    
    // jarvis.audio.say(text) -> bool
    // speaks text in the current language with the offline TTS voice.
    // returns false when no voice is installed for that language (see tts.rs).
    let say_fn = lua.create_function(|_, text: String| Ok(say(&text, None)))?;
    audio.set("say", say_fn)?;

    // jarvis.audio.say_lang(text, lang) -> bool   (lang: "ru", "ua", "en")
    let say_lang_fn = lua.create_function(|_, (text, lang): (String, String)| {
        Ok(say(&text, Some(&lang)))
    })?;
    audio.set("say_lang", say_lang_fn)?;

    // jarvis.audio.can_say([lang]) -> bool
    let can_say_fn = lua.create_function(|_, lang: Option<String>| Ok(can_say(lang.as_deref())))?;
    audio.set("can_say", can_say_fn)?;

    jarvis.set("audio", audio)?;
    
    Ok(())
}
#[cfg(feature = "tts")]
fn say(text: &str, lang: Option<&str>) -> bool {
    match lang {
        Some(lang) => crate::tts::say_lang(text, lang),
        None => crate::tts::say(text),
    }
}

#[cfg(feature = "tts")]
fn can_say(lang: Option<&str>) -> bool {
    let lang = lang.map(str::to_string).unwrap_or_else(crate::i18n::get_language);
    crate::tts::is_available(&lang)
}

#[cfg(not(feature = "tts"))]
fn say(text: &str, _lang: Option<&str>) -> bool {
    log::warn!("[Lua] jarvis.audio.say: built without text-to-speech");
    log::debug!("[Lua] jarvis.audio.say: dropped text '{}'", text);
    false
}

#[cfg(not(feature = "tts"))]
fn can_say(_lang: Option<&str>) -> bool {
    false
}
