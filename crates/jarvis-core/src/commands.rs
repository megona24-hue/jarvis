use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::fs;
use std::time::Duration;
use std::process::{Child, Command};

use seqdiff::ratio;

mod structs;
pub use structs::*;

use crate::{config, i18n, APP_DIR};

#[cfg(feature = "lua")]
use crate::lua::{self, SandboxLevel, CommandContext};

// lenient: skips packs that fail to read or parse (used on startup)
pub fn parse_commands() -> Result<Vec<JCommandsList>, String> {
    parse_commands_impl(false)
}

// strict: any pack that fails to read or parse fails the whole call.
// used on reload, so a typo in one pack can't silently drop it from the running list.
pub fn parse_commands_strict() -> Result<Vec<JCommandsList>, String> {
    parse_commands_impl(true)
}

fn parse_commands_impl(strict: bool) -> Result<Vec<JCommandsList>, String> {
    let mut commands: Vec<JCommandsList> = Vec::new();

    let commands_path = APP_DIR.join(config::COMMANDS_PATH);
    let cmd_dirs = fs::read_dir(&commands_path)
        .map_err(|e| format!("Error reading commands directory {:?}: {}", commands_path, e))?;

    for entry in cmd_dirs {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                let msg = format!("Error reading an entry in {:?}: {}", commands_path, e);
                if strict {
                    return Err(msg);
                }
                warn!("{}", msg);
                continue;
            }
        };
        let cmd_path = entry.path();

        // packs are folders; skip loose files (e.g. notes.txt) instead of
        // probing "notes.txt/command.toml", which errors on some platforms
        if !cmd_path.is_dir() {
            continue;
        }

        let toml_file = cmd_path.join("command.toml");
        
        // a folder without command.toml is not a pack; an I/O error checking for it is a failure
        match toml_file.try_exists() {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                let msg = format!("Cannot check {}: {}", toml_file.display(), e);
                if strict {
                    return Err(msg);
                }
                warn!("{}", msg);
                continue;
            }
        }
        
        let content = match fs::read_to_string(&toml_file) {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("Failed to read {}: {}", toml_file.display(), e);
                if strict {
                    return Err(msg);
                }
                warn!("{}", msg);
                continue;
            }
        };

        let file: JCommandsList = match toml::from_str(&content) {
            Ok(f) => f,
            Err(e) => {
                let msg = format!("Failed to parse {}: {}", toml_file.display(), e);
                if strict {
                    return Err(msg);
                }
                warn!("{}", msg);
                continue;
            }
        };

        commands.push(JCommandsList {
            path: cmd_path,
            commands: file.commands,
        });
    }

    if commands.is_empty() {
        Err("No commands found".into())
    } else {
        info!("Loaded {} command pack(s)", commands.len());
        Ok(commands)
    }
}


pub fn commands_hash(commands: &[JCommandsList]) -> String {
    use sha2::{Sha256, Digest};
    
    let mut hasher = Sha256::new();
    
    let lang = i18n::get_language();
    hasher.update(lang.as_bytes());
    hasher.update(b"|");

    // collect all command ids and phrases for current language, sorted
    let mut all_data: Vec<(&str, _)> = commands.iter()
        .flat_map(|ac| ac.commands.iter().map(|c| (c.id.as_str(), c.get_phrases(&lang))))
        .collect();
    all_data.sort_by_key(|(id, _)| *id);
    
    for (id, phrases) in all_data {
        hasher.update(id.as_bytes());
        for phrase in phrases.iter() {
            hasher.update(phrase.as_bytes());
        }
    }
    
    format!("{:x}", hasher.finalize())
}


pub fn fetch_command<'a>(
    phrase: &str,
    commands: &'a [JCommandsList],
) -> Option<(&'a PathBuf, &'a JCommand)> {
    let lang = i18n::get_language();

    let phrase = phrase.trim().to_lowercase();
    if phrase.is_empty() {
        return None;
    }

    let phrase_chars: Vec<char> = phrase.chars().collect();
    let phrase_words: Vec<&str> = phrase.split_whitespace().collect();

    let mut result: Option<(&PathBuf, &JCommand)> = None;
    let mut best_score = config::CMD_RATIO_THRESHOLD;

    for cmd_list in commands {
        for cmd in &cmd_list.commands {
            let cmd_phrases = cmd.get_phrases(&lang);
            
            for cmd_phrase in cmd_phrases.iter() {
                let cmd_phrase_lower = cmd_phrase.trim().to_lowercase();
                let cmd_phrase_chars: Vec<char> = cmd_phrase_lower.chars().collect();
                
                // character-level similarity
                let char_ratio = ratio(&phrase_chars, &cmd_phrase_chars);
                
                // word-level similarity
                let cmd_words: Vec<&str> = cmd_phrase_lower.split_whitespace().collect();
                let word_score = word_overlap_score(&phrase_words, &cmd_words);
                
                // combined score
                let score = (char_ratio * 0.6) + (word_score * 0.4);
                
                // early exit on perfect match
                if score >= 99.0 {
                    debug!("Perfect match: '{}' -> '{}'", phrase, cmd_phrase_lower);
                    return Some((&cmd_list.path, cmd));
                }
                
                if score > best_score {
                    best_score = score;
                    result = Some((&cmd_list.path, cmd));
                }
            }
        }
    }

    if let Some((_, cmd)) = result {
        info!("Fuzzy match: '{}' -> cmd '{}' (score: {:.1}%)", phrase, cmd.id, best_score);
    } else {
        debug!("No match for '{}' (best: {:.1}%)", phrase, best_score);
    }
    
    result
}


fn word_overlap_score(input_words: &[&str], cmd_words: &[&str]) -> f64 {
    if input_words.is_empty() || cmd_words.is_empty() {
        return 0.0;
    }

    let mut matched = 0.0;
    
    // pre-compute cmd word chars to avoid repeated allocations
    let cmd_word_chars: Vec<Vec<char>> = cmd_words
        .iter()
        .map(|w| w.chars().collect())
        .collect();
    
    for input_word in input_words {
        let input_chars: Vec<char> = input_word.chars().collect();
        
        let best_word_match = cmd_word_chars
            .iter()
            .map(|cw| ratio(&input_chars, cw))
            .fold(0.0_f64, f64::max);
        
        if best_word_match > 70.0 {
            matched += best_word_match / 100.0;
        }
    }

    let max_words = input_words.len().max(cmd_words.len()) as f64;
    (matched / max_words) * 100.0
}




pub fn execute_exe(exe: &str, args: &[String]) -> std::io::Result<Child> {
    Command::new(exe).args(args).spawn()
}

// Runs a shell command from the command pack's folder, so packs can ship
// helper scripts (e.g. .ps1) and reference them by relative path.
pub fn execute_cli(cmd: &str, args: &[String], cwd: &Path) -> std::io::Result<Child> {
    debug!("Spawning: cmd /C {} {:?} (in {})", cmd, args, cwd.display());

    let mut command = if cfg!(target_os = "windows") {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(cmd).args(args);
        c
    } else {
        let mut c = Command::new("sh");
        c.arg("-c").arg(cmd).args(args);
        c
    };

    if cwd.is_dir() {
        command.current_dir(cwd);
    }

    #[cfg(target_os = "windows")]
    {
        // don't flash a console window for every voice command
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    command.spawn()
}

pub fn execute_command(cmd_path: &PathBuf, cmd_config: &JCommand, phrase: Option<&str>, slots: Option<&HashMap<String, SlotValue>>) -> Result<bool, String> {
    // execute command by the type
    match cmd_config.cmd_type.as_str() {

        // BRUH
        "voice" => Ok(true),
        
        // LUA command
        #[cfg(feature = "lua")]
        "lua" => {
            execute_lua_command(cmd_path, cmd_config, phrase, slots)
        }

        // AutoHotkey command
        // @TODO: Consider adding ahk source files execution?
        "ahk" => {
            let exe_path_absolute = Path::new(&cmd_config.exe_path);
            let exe_path_local = cmd_path.join(&cmd_config.exe_path);

            let exe_path = if exe_path_absolute.exists() {
                exe_path_absolute
            } else {
                exe_path_local.as_path()
            };

            execute_exe(exe_path.to_str().unwrap(), &cmd_config.exe_args)
                .map(|_| true)
                .map_err(|e| format!("AHK process spawn error: {}", e))
        }
        
        // CLI command type
        // @TODO: Consider security restrictions
        "cli" => {
            execute_cli(&cmd_config.cli_cmd, &cmd_config.cli_args, cmd_path)
                .map(|_| true)
                .map_err(|e| format!("CLI command error: {}", e))
        }
        
        // TERMINATOR command (T1000)
        "terminate" => {
            std::thread::sleep(Duration::from_secs(2));
            std::process::exit(0);
        }
        
        // STOP CHANING
        "stop_chaining" => Ok(false),

        // other
        _ => {
            error!("Command type unknown: {}", cmd_config.cmd_type);
            Err(format!("Command type unknown: {}", cmd_config.cmd_type).into())
        }
    }
}

// look up a command by its ID
pub fn get_command_by_id<'a>(
    commands: &'a [JCommandsList],
    id: &str,
) -> Option<(&'a PathBuf, &'a JCommand)> {
    for cmd_list in commands {
        for cmd in &cmd_list.commands {
            if cmd.id == id {
                return Some((&cmd_list.path, cmd));
            }
        }
    }
    None
}

pub fn list_paths(commands: &[JCommandsList]) -> Vec<&Path> {
    commands.iter().map(|x| x.path.as_path()).collect()
}

#[cfg(feature = "lua")]
fn execute_lua_command(
    cmd_path: &PathBuf,
    cmd_config: &JCommand,
    phrase: Option<&str>,
    slots: Option<&HashMap<String, SlotValue>>
) -> Result<bool, String> {
    // get script path

    let script_name = if cmd_config.script.is_empty() {
        "script.lua"
    } else {
        &cmd_config.script
    };
    
    let script_path = cmd_path.join(script_name);
    
    if !script_path.exists() {
        return Err(format!("Lua script not found: {}", script_path.display()));
    }
    
    // parse sandbox level
    let sandbox = SandboxLevel::from_str(&cmd_config.sandbox);

    // create context
    let context = CommandContext {
        phrase: phrase.unwrap_or("").to_string(),
        command_id: cmd_config.id.clone(),
        command_path: cmd_path.clone(),
        language: i18n::get_language(),
        slots: slots.map(|s| s.clone()),
    };
    
    // get timeout
    let timeout = Duration::from_millis(cmd_config.timeout);
    
    info!("Executing Lua command: {} (sandbox: {:?}, timeout: {:?})", 
          cmd_config.id, sandbox, timeout);
    
    // execute
    match lua::execute(&script_path, context, sandbox, timeout) {
        Ok(result) => {
            info!("Lua command {} completed (chain: {})", cmd_config.id, result.chain);
            Ok(result.chain)
        }
        Err(e) => {
            error!("Lua command {} failed: {}", cmd_config.id, e);
            Err(e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const KNOWN_TYPES: &[&str] = &["lua", "ahk", "cli", "voice", "terminate", "stop_chaining"];

    fn bundled_commands_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/commands")
    }

    // Every bundled command pack must load: the loader only reads command.toml
    // and silently skips anything it can't parse.
    #[test]
    fn bundled_command_packs_all_load() {
        let mut ids = HashSet::new();
        let mut packs = 0;

        for entry in fs::read_dir(bundled_commands_dir()).unwrap().flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let name = dir.file_name().unwrap().to_string_lossy().to_string();

            assert!(!dir.join("command.yaml").exists(), "{name}: old command.yaml is not loaded, use command.toml");

            let content = fs::read_to_string(dir.join("command.toml"))
                .unwrap_or_else(|e| panic!("{name}: no command.toml: {e}"));
            let list: JCommandsList = toml::from_str(&content)
                .unwrap_or_else(|e| panic!("{name}: command.toml does not parse: {e}"));
            assert!(!list.commands.is_empty(), "{name}: no commands");
            packs += 1;

            for cmd in &list.commands {
                let id = &cmd.id;
                assert!(ids.insert(id.clone()), "{name}: duplicate command id {id}");
                assert!(KNOWN_TYPES.contains(&cmd.cmd_type.as_str()), "{name}/{id}: unknown type {}", cmd.cmd_type);
                assert!(!cmd.get_all_phrases().is_empty(), "{name}/{id}: no phrases");

                match cmd.cmd_type.as_str() {
                    "lua" => {
                        let script = if cmd.script.is_empty() { "script.lua" } else { &cmd.script };
                        assert!(dir.join(script).is_file(), "{name}/{id}: missing {script}");
                    }
                    "ahk" => {
                        assert!(dir.join(&cmd.exe_path).is_file(), "{name}/{id}: missing {}", cmd.exe_path);
                    }
                    "cli" => {
                        assert!(!cmd.cli_cmd.is_empty(), "{name}/{id}: empty cli_cmd");
                        // helper scripts run with the pack folder as working dir
                        if let Some(pos) = cmd.cli_args.iter().position(|a| a.eq_ignore_ascii_case("-File")) {
                            let script = &cmd.cli_args[pos + 1];
                            assert!(dir.join(script).is_file(), "{name}/{id}: missing {script}");
                        }
                    }
                    _ => {}
                }
            }
        }

        assert!(packs >= 11, "expected all bundled packs, found {packs}");
    }

    #[cfg(feature = "lua")]
    fn run_pack_script(pack: &str, script: &str, phrase: &str, lang: &str, state_dir: &Path) -> lua::CommandResult {
        let src = bundled_commands_dir().join(pack).join(script);
        let dst = state_dir.join(script);
        fs::copy(&src, &dst).unwrap();

        let context = CommandContext {
            phrase: phrase.to_string(),
            command_id: "test".to_string(),
            command_path: state_dir.to_path_buf(),
            language: lang.to_string(),
            slots: None,
        };
        lua::execute(&dst, context, SandboxLevel::Standard, Duration::from_secs(5)).unwrap()
    }

    // set_city works without the GLiNER slot model: the city is taken from the phrase
    #[cfg(feature = "lua")]
    #[test]
    fn weather_set_city_from_phrase() {
        let dir = tempfile::tempdir().unwrap();
        run_pack_script("weather", "set_city.lua", "установи город казань", "ru", dir.path());

        let state = fs::read_to_string(dir.path().join(".state.json")).unwrap();
        assert!(state.contains("казань"), "state: {state}");
    }

    // an incomplete phrase must not overwrite the saved city with "на"/"to"
    #[cfg(feature = "lua")]
    #[test]
    fn weather_set_city_ignores_incomplete_phrase() {
        let dir = tempfile::tempdir().unwrap();
        run_pack_script("weather", "set_city.lua", "установи город казань", "ru", dir.path());
        run_pack_script("weather", "set_city.lua", "смени город на", "ru", dir.path());
        run_pack_script("weather", "set_city.lua", "set city to", "en", dir.path());

        let state = fs::read_to_string(dir.path().join(".state.json")).unwrap();
        assert!(state.contains("казань"), "state: {state}");
    }
}
