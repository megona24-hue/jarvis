use std::io::{self, Write};

use jarvis_core::{DB, JCommandsList, commands, config, db, i18n, intent, models, tts};

fn print_help() {
    println!("
--## Jarvis CLI - Testing Tool ##--

Commands:
  classify <text>    - Test intent classification
  execute <text>     - Simulate voice input and execute command
  list               - List all loaded commands
  phrases            - List all training phrases
  hash               - Show commands hash
  settings           - Dump all settings
  say <text>         - Speak text with the offline voice (current language)
  wav <lang> <file> <text> - Save speech to a WAV file (lang: ru, ua, en)
  help               - Show this help
  exit               - Exit the CLI
");
}

fn synthesize(lang: &str, text: &str) -> Option<tts::Speech> {
    let started = std::time::Instant::now();
    match tts::synthesize(text, lang) {
        Ok(speech) => {
            println!(
                "  {:.1}s of audio at {} Hz, made in {} ms",
                speech.duration().as_secs_f32(),
                speech.sample_rate,
                started.elapsed().as_millis()
            );
            Some(speech)
        }
        Err(e) => {
            println!("  ✗ {}", e);
            None
        }
    }
}

fn say_text(lang: &str, text: &str) {
    if let Some(speech) = synthesize(lang, text) {
        let length = speech.duration();
        jarvis_core::audio::play_samples(speech.samples, speech.sample_rate);
        std::thread::sleep(length);
    }
}

fn save_speech(lang: &str, file: &str, text: &str) {
    let Some(speech) = synthesize(lang, text) else { return };
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: speech.sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let result = hound::WavWriter::create(file, spec).and_then(|mut w| {
        for s in &speech.samples {
            w.write_sample((s * i16::MAX as f32) as i16)?;
        }
        w.finalize()
    });
    match result {
        Ok(()) => println!("  Saved {}", file),
        Err(e) => println!("  ✗ Can't write {}: {}", file, e),
    }
}

fn list_commands(commands: &[JCommandsList]) {
    println!("\n[ Loaded Commands ]");
    for cmd_list in commands {
        println!("  📁 {}", cmd_list.path.display());
        for cmd in &cmd_list.commands {
            println!("     ├─ id: {}", cmd.id);
            println!("     ├─ type: {}", cmd.cmd_type);
            println!("     └─ phrases: {} languages", cmd.phrases.len());
        }
    }
    println!();
}

fn list_phrases(commands: &[JCommandsList]) {
    println!("\n[ Training Phrases ]");
    for cmd_list in commands {
        for cmd in &cmd_list.commands {
            println!("  [{}]", cmd.id);
            for (lang, phrases) in &cmd.phrases {
                println!("    lang: {}", lang);
                for phrase in phrases {
                    println!("      - {}", phrase);
                }
            }
        }
    }
    println!();
}

async fn classify_text(text: &str) {
    match intent::classify(text).await {
        Some((intent_id, confidence)) => {
            println!("  ✓ Intent: {} (confidence: {:.2}%)", intent_id, confidence * 100.0);
        }
        None => {
            println!("  ✗ No intent matched (below threshold)");
        }
    }
}

async fn execute_text(commands: &[JCommandsList], text: &str) {
    // try intent classification first
    if let Some((intent_id, confidence)) = intent::classify(text).await {
        println!("  Intent: {} (confidence: {:.2}%)", intent_id, confidence * 100.0);
        
        if let Some((cmd_path, cmd)) = intent::get_command_by_intent(commands, &intent_id) {
            println!("  Command: {:?}", cmd_path);
            println!("  Type: {}", cmd.cmd_type);
            println!("  Executing...");
            
            match commands::execute_command(cmd_path, cmd, Some(text), None) {
                Ok(chain) => println!("  ✓ Success (chain: {})", chain),
                Err(e) => println!("  ✗ Error: {}", e),
            }
            return;
        }
    }
    
    // fallback to levenshtein
    println!("  Intent not matched, trying levenshtein fallback...");
    if let Some((cmd_path, cmd)) = commands::fetch_command(text, commands) {
        println!("  Command: {:?}", cmd_path);
        println!("  Type: {}", cmd.cmd_type);
        println!("  Executing...");
        
        match commands::execute_command(cmd_path, cmd, Some(text), None) {
            Ok(chain) => println!("  ✓ Success (chain: {})", chain),
            Err(e) => println!("  ✗ Error: {}", e),
        }
    } else {
        println!("  ✗ No command matched");
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // init logging
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info")
    ).init();
    
    println!("Jarvis CLI v{}", config::APP_VERSION.unwrap_or("unknown"));

    // init dirs
    config::init_dirs()?;
    
    // init settings
    let settings = db::init();
    DB.set(settings.arc().clone())
        .expect("DB already initialized");

    // init i18n (intent classifier trains for the configured language)
    i18n::init(&settings.lock().language);

    // parse commands
    println!("\n[*] Loading commands...");
    let cmds = match commands::parse_commands() {
        Ok(c) => {
            println!("    Loaded {} command groups", c.len());
            c
        }
        Err(e) => {
            println!("    Warning: {}", e);
            Vec::new()
        }
    };
    jarvis_core::set_commands_list(cmds);
    
    // init models registry (intent classifier needs it)
    if let Err(e) = models::init() {
        println!("    Warning: models registry init failed: {}", e);
    }

    // init intent classifier
    println!("[*] Initializing intent classifier...");
    match intent::init(&jarvis_core::commands_list()).await {
        Ok(_) => println!("    Intent classifier ready"),
        Err(e) => println!("    Warning: {}", e),
    }
    
    // init sound
    println!("[*] Initializing audio...");
    if let Err(e) = jarvis_core::audio::init() {
        println!("    Warning: Audio init failed: {:?}", e);
    }

    print_help();

    // REPL loop
    let mut input = String::new();
    loop {
        print!("jarvis> ");
        io::stdout().flush()?;
        
        input.clear();
        io::stdin().read_line(&mut input)?;
        let input = input.trim();
        
        if input.is_empty() {
            continue;
        }
        
        let parts: Vec<&str> = input.splitn(2, ' ').collect();
        let cmd = parts[0];
        let arg = parts.get(1).copied().unwrap_or("");
        
        match cmd {
            "exit" | "quit" | "q" => {
                println!("Bye!");
                break;
            }
            "help" | "h" | "?" => print_help(),
            "list" | "ls" => list_commands(&jarvis_core::commands_list()),
            "phrases" => list_phrases(&jarvis_core::commands_list()),
            "hash" => {
                let hash = commands::commands_hash(&jarvis_core::commands_list());
                println!("  Commands hash: {}", hash);
            }
            "settings" => {
                println!("\n[ Current Settings ]");
                for (key, val) in settings.dump() {
                    println!("  {} = {}", key, val);
                }
                println!();
            }
            "classify" | "c" => {
                if arg.is_empty() {
                    println!("  Usage: classify <text>");
                } else {
                    classify_text(arg).await;
                }
            }
            "execute" | "exec" | "e" => {
                if arg.is_empty() {
                    println!("  Usage: execute <text>");
                } else {
                    execute_text(&jarvis_core::commands_list(), arg).await;
                }
            }
            "say" => {
                if arg.is_empty() {
                    println!("  Usage: say <text>");
                } else {
                    say_text(&i18n::get_language(), arg);
                }
            }
            "wav" => {
                let mut it = arg.splitn(3, ' ');
                match (it.next(), it.next(), it.next()) {
                    (Some(lang), Some(file), Some(text)) if !text.trim().is_empty() => {
                        save_speech(lang, file, text)
                    }
                    _ => println!("  Usage: wav <lang> <file> <text>"),
                }
            }
            "reload" => {
                match commands::parse_commands_strict() {
                    Ok(cmds) => {
                        if let Err(e) = intent::reload(&cmds).await {
                            println!("  Warning: intent classifier reload failed, using fuzzy matching only: {}", e);
                        }
                        println!("  Reloaded {} command groups", cmds.len());
                        jarvis_core::set_commands_list(cmds);
                    }
                    Err(e) => println!("  Reload failed, keeping current commands: {}", e),
                }
            }
            _ => {
                // treat unknown commands as text to classify
                classify_text(input).await;
            }
        }
    }
    
    Ok(())
}
