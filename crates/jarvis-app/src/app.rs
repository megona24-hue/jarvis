use std::sync::mpsc::Receiver;
use std::time::{Duration, SystemTime};

use jarvis_core::{audio_buffer::AudioRingBuffer, audio_processing, commands, config, listener, recorder, stt, intent, voices, ipc::{self, IpcEvent}, i18n, slots};
use rand::seq::SliceRandom;

use crate::{is_muted, set_muted, should_stop, AppRequest};

// VAD state machine
#[derive(Debug, Clone, Copy, PartialEq)]
enum VadState {
    WaitingForVoice,
    VoiceActive,
}

pub fn start(requests_rx: Receiver<AppRequest>, rt: &tokio::runtime::Runtime) -> Result<(), ()> {
    main_loop(requests_rx, rt)
}

fn main_loop(requests_rx: Receiver<AppRequest>, rt: &tokio::runtime::Runtime) -> Result<(), ()> {
    let frame_length: usize = 512;
    let sample_rate: usize = 16000;
    let mut frame_buffer: Vec<i16> = vec![0; frame_length];
    
    // ring buffer: keeps last 5 seconds of audio (pre-roll)
    let mut audio_buffer = AudioRingBuffer::new(5.0, frame_length, sample_rate);

    // VAD state
    let mut vad_state = VadState::WaitingForVoice;
    let mut silence_frames: u32 = 0;
    
    // how many frames of silence before we consider speech ended
    // 1.5 seconds = 1.5 * (16000 / 512) ≈ 47 frames
    let silence_threshold: u32 = ((1.5 * sample_rate as f32) / frame_length as f32) as u32;
    
    voices::play_greet();

    match recorder::start_recording() {
        Ok(_) => info!("Recording started. Microphone: {}", 
            recorder::get_audio_device_name(recorder::get_selected_microphone_index())),
        Err(_) => {
            error!("Cannot start recording.");
            return Err(());
        }
    }

    // whether the microphone is currently capturing (false while muted)
    let mut mic_active = true;

    ipc::send(IpcEvent::Idle);

    // ### WAKE WORD DETECTION LOOP
    'wake_word: loop {
        if should_stop() {
            info!("Stop signal received, shutting down...");
            voices::play_goodbye();
            ipc::send(IpcEvent::Stopping);
            break;
        }

        // drop any half-heard speech, so nothing from before a pause is processed later
        macro_rules! discard_partial_audio {
            () => {
                vad_state = VadState::WaitingForVoice;
                silence_frames = 0;
                audio_buffer.clear();
                stt::reset_wake_recognizer();
                listener::reset();
                stt::reset_speech_recognizer();
                audio_processing::reset();
            };
        }

        // ### MUTE
        // apply a pending mute/unmute before anything else, so a queued request
        // (e.g. a slow reload) can't keep the mic open after the GUI shows muted
        if is_muted() {
            if mic_active {
                discard_partial_audio!();
                if recorder::stop_recording().is_ok() {
                    mic_active = false;
                    info!("Microphone released (muted).");
                } else {
                    // keep mic_active set, so the next pass retries the stop;
                    // GUI requests below are still served meanwhile
                    error!("Cannot release microphone while muted, retrying.");
                }
            }
        } else if !mic_active {
            match recorder::start_recording() {
                Ok(_) => {
                    mic_active = true;
                    info!("Microphone resumed.");
                }
                Err(_) => {
                    error!("Cannot resume recording after unmute.");
                    ipc::send(IpcEvent::Error { message: "Cannot resume recording after unmute".to_string() });
                    set_muted(true);
                    continue 'wake_word;
                }
            }
        }

        // ### GUI REQUESTS (text commands work while muted too)
        if let Ok(request) = requests_rx.try_recv() {
            // a typed command (e.g. one using jarvis.sleep) or a reload can take a
            // while and blocks this loop, so a mute pressed meanwhile couldn't
            // release the mic: release it up front. the unmute branch above
            // restarts it afterwards if not muted.
            if mic_active {
                discard_partial_audio!();
                if recorder::stop_recording().is_ok() {
                    mic_active = false;
                }
            }
            match request {
                AppRequest::TextCommand(text) => process_text_command(&text, &rt),
                AppRequest::ReloadCommands => reload_commands(&rt),
            }
            continue 'wake_word;
        }

        // muted (or mic not resumed): don't read or process any audio
        if is_muted() || !mic_active {
            std::thread::sleep(Duration::from_millis(50));
            continue 'wake_word;
        }

        recorder::read_microphone(&mut frame_buffer);
        let processed = audio_processing::process(&frame_buffer);
        
        match vad_state {
            VadState::WaitingForVoice => {
                // always buffer audio
                audio_buffer.push(&frame_buffer);
                
                if processed.is_voice {
                    // voice started! flush buffer to Vosk
                    info!("VAD: Voice started, flushing {} buffered frames", audio_buffer.len());
                    
                    for buffered_frame in audio_buffer.drain_all() {
                        listener::data_callback(&buffered_frame);
                    }
                    
                    vad_state = VadState::VoiceActive;
                    silence_frames = 0;
                }
            }
            
            VadState::VoiceActive => {
                // dual-feed: speech recognizer gets frames in parallel with wake word detector
                let _ = stt::recognize(&frame_buffer, false);

                // feed to wake word detector
                if let Some(_keyword_index) = listener::data_callback(&frame_buffer) {
                    // WAKE WORD DETECTED!
                    info!("Wake word activated!");
                    ipc::send(IpcEvent::WakeWordDetected);
                    
                    stt::reset_wake_recognizer();
                    audio_processing::reset();

                    // brief sniff to keep feeding STT while transitioning
                    let sniff_frames = ((0.3 * sample_rate as f32) / frame_length as f32) as u32;
                    for _ in 0..sniff_frames {
                        recorder::read_microphone(&mut frame_buffer);
                        audio_processing::process(&frame_buffer);
                        stt::recognize(&frame_buffer, false);
                    }

                    ipc::send(IpcEvent::Listening);
                    recognize_command(&mut frame_buffer, &rt, frame_length, sample_rate, true);

                    // reset state after command
                    vad_state = VadState::WaitingForVoice;
                    silence_frames = 0;
                    audio_buffer.clear();
                    stt::reset_wake_recognizer();
                    stt::reset_speech_recognizer(); // NOW reset, after command is done
                    audio_processing::reset();
                    ipc::send(IpcEvent::Idle);
                    
                    continue 'wake_word;
                }
                
                // track silence
                if processed.is_voice {
                    silence_frames = 0;
                } else {
                    silence_frames += 1;
                    
                    if silence_frames > silence_threshold {
                        debug!("VAD: Silence timeout, returning to wait state");
                        vad_state = VadState::WaitingForVoice;
                        silence_frames = 0;
                        stt::reset_wake_recognizer();
                        stt::reset_speech_recognizer(); // reset since we were dual-feeding
                    }
                }
            }
        }
    }

    if mic_active {
        recorder::stop_recording().ok();
    }
    ipc::send(IpcEvent::Stopping);

    Ok(())
}


// Voice recognition for command after wake word
fn recognize_command(
    frame_buffer: &mut [i16],
    rt: &tokio::runtime::Runtime,
    frame_length: usize,
    sample_rate: usize,
    prefed_audio: bool
) {
    let mut audio_buffer = AudioRingBuffer::new(2.0, frame_length, sample_rate);
    let mut vad_state = if prefed_audio {
        VadState::VoiceActive
    } else {
        VadState::WaitingForVoice
    };
    let mut silence_frames: u32 = 0;
    let mut start = SystemTime::now();
    let mut first_recognition = prefed_audio;
    
    // longer silence threshold for commands (user might pause to think)
    // 5 seconds
    let silence_threshold: u32 = ((5.0 * sample_rate as f32) / frame_length as f32) as u32;
    
    loop {
        if crate::should_stop() || is_muted() {
            return;
        }
        
        recorder::read_microphone(frame_buffer);
        let processed = audio_processing::process(frame_buffer);
        
        match vad_state {
            VadState::WaitingForVoice => {
                audio_buffer.push(frame_buffer);
                
                if processed.is_voice {
                    // flush buffer to STT
                    for buffered_frame in audio_buffer.drain_all() {
                        stt::recognize(&buffered_frame, false);
                    }
                    vad_state = VadState::VoiceActive;
                    silence_frames = 0;
                } else {
                    silence_frames += 1;
                    
                    if silence_frames > silence_threshold {
                        info!("Long silence detected, returning to wake word mode.");
                        return;
                    }
                }
            }
            
            VadState::VoiceActive => {
                // feed to STT
                if let Some(mut recognized_voice) = stt::recognize(frame_buffer, false) {
                    info!("Recognized voice: {}", recognized_voice);
                    
                    ipc::send(IpcEvent::SpeechRecognized {
                        text: recognized_voice.clone(),
                    });
                    
                    recognized_voice = recognized_voice.to_lowercase();
                    
                    // check if wake word repeated (reactivate)
                    let wake_phrases = config::get_wake_phrases(&i18n::get_language());
                    let contains_wake = wake_phrases.iter().any(|wp| recognized_voice.contains(wp));

                    if contains_wake {
                        // strip the wake word
                        let mut remaining = recognized_voice.clone();
                        for wp in wake_phrases {
                            remaining = remaining.replace(wp, "");
                        }
                        let remaining = remaining.trim();

                        if remaining.is_empty() {
                            if first_recognition {
                                // leftover wake word from dual-feed, just discard it
                                info!("Discarding initial wake word from prefed audio");
                                first_recognition = false;
                                stt::reset_speech_recognizer();
                                voices::play_reply();
                                vad_state = VadState::WaitingForVoice;
                                silence_frames = 0;
                                start = SystemTime::now();
                                audio_buffer.clear();
                                continue;
                            }

                            // just wake word, no command - reactivate
                            info!("Wake word repeated during chaining, reactivating...");
                            voices::play_reply();
                            stt::reset_speech_recognizer();
                            ipc::send(IpcEvent::Listening);
                            
                            vad_state = VadState::WaitingForVoice;
                            silence_frames = 0;
                            start = SystemTime::now();
                            audio_buffer.clear();
                            continue;
                        } else {
                            // wake word + command in one phrase - execute the command part
                            info!("Wake word + command during chaining: '{}'", remaining);
                            recognized_voice = remaining.to_string();
                            // fall through to command execution below
                        }
                    }

                    first_recognition = false;
                    
                    // filter activation phrases
                    // for tbr in config::ASSISTANT_PHRASES_TBR {
                    //     recognized_voice = recognized_voice.replace(tbr, "");
                    // }
                    for tbr in config::get_phrases_to_remove(&i18n::get_language()) {
                        recognized_voice = recognized_voice.replace(tbr, "");
                    }

                    recognized_voice = recognized_voice.trim().to_string();
                    
                    if recognized_voice.len() < 5 {
                        debug!("Ignoring too short recognition: '{}'", recognized_voice);
                        continue;
                    }

                    if recognized_voice.is_empty() {
                        continue;
                    }
                    
                    // execute command and check if we should chain
                    let should_chain = execute_command(&recognized_voice, rt);
                    
                    if should_chain {
                        // chain: reset and continue listening
                        info!("Chaining enabled, continuing to listen...");
                        stt::reset_speech_recognizer();
                        vad_state = VadState::WaitingForVoice;
                        silence_frames = 0;
                        start = SystemTime::now();
                        audio_buffer.clear();
                        ipc::send(IpcEvent::Listening);
                        continue;
                    } else {
                        // no chain: return to wake word
                        info!("No chain, returning to wake word mode.");
                        return;
                    }
                }
                
                // track silence
                if processed.is_voice {
                    silence_frames = 0;
                } else {
                    silence_frames += 1;
                    
                    if silence_frames > silence_threshold {
                        info!("Long silence detected, returning to wake word mode.");
                        return;
                    }
                }
            }
        }
        
        // timeout
        if let Ok(elapsed) = start.elapsed() {
            if elapsed > config::CMS_WAIT_DELAY {
                info!("Command timeout, returning to wake word mode.");
                return;
            }
        }
    }
}


fn process_text_command(text: &str, rt: &tokio::runtime::Runtime) {
    info!("Processing text command: {}", text);
    
    ipc::send(IpcEvent::SpeechRecognized { text: text.to_string() });
    
    let mut filtered = text.to_lowercase();
    // for tbr in config::ASSISTANT_PHRASES_TBR {
    //     filtered = filtered.replace(tbr, "");
    // }
    for tbr in config::get_phrases_to_remove(&i18n::get_language()) {
        filtered = filtered.replace(tbr, "");
    }

    let filtered = filtered.trim();
    
    if filtered.is_empty() {
        ipc::send(IpcEvent::Idle);
        return;
    }
    
    // text commands never chain
    execute_command(filtered, rt);
}


// Execute command, returns true if chaining should continue
fn execute_command(text: &str, rt: &tokio::runtime::Runtime) -> bool {
    // snapshot: a reload during execution won't pull the list out from under us
    let commands_list = jarvis_core::commands_list();
    if commands_list.is_empty() {
        ipc::send(IpcEvent::Error { message: "Commands not loaded".to_string() });
        ipc::send(IpcEvent::Idle);
        return false;
    }
    
    let by_intent = match rt.block_on(intent::classify(text)) {
        Some((intent_id, confidence)) => {
            info!("Intent recognized: {} (confidence: {:.2})", intent_id, confidence);
            let found = intent::get_command_by_intent(&commands_list, &intent_id);
            if found.is_none() {
                // e.g. a stale intent after a failed classifier reload
                warn!("Intent '{}' has no matching command", intent_id);
            }
            found
        }
        None => None,
    };

    let cmd_result = by_intent.or_else(|| {
        info!("No command from intent, trying levenshtein fallback...");
        commands::fetch_command(text, &commands_list)
    });
    
    if let Some((cmd_path, cmd_config)) = cmd_result {
        info!("Command found: {:?}", cmd_path);
        
        // extract slots if needed
        let extracted_slots = if !cmd_config.slots.is_empty() {
            let s = slots::extract(text, &cmd_config.slots);
            if !s.is_empty() {
                info!("Extracted slots: {:?}", s);
            }
            Some(s)
        } else {
            None
        };

        match commands::execute_command(&cmd_path, &cmd_config, Some(&text), extracted_slots.as_ref()) {
            Ok(chain) => {
                info!("Command executed successfully");
                // voices::play_ok();
                voices::play_random_from(cmd_config.get_sounds(&i18n::get_language()).as_slice());
                ipc::send(IpcEvent::CommandExecuted {
                    id: cmd_config.id.clone(),
                    success: true,
                });
                ipc::send(IpcEvent::Idle);
                return chain; // return chain status from command
            }
            Err(msg) => {
                error!("Error executing command: {}", msg);
                voices::play_error();
                ipc::send(IpcEvent::CommandExecuted {
                    id: cmd_config.id.clone(),
                    success: false,
                });
                ipc::send(IpcEvent::Error { message: msg.to_string() });
            }
        }
    } else {
        info!("No command found for: {}", text);
        voices::play_not_found();
        ipc::send(IpcEvent::Error { 
            message: format!("Command not found: {}", text) 
        });
    }
    
    ipc::send(IpcEvent::Idle);
    false // no chain on error or not found
}


// re-read commands from disk and retrain the intent classifier.
// on parse failure the current commands stay in place.
fn reload_commands(rt: &tokio::runtime::Runtime) {
    info!("Reloading commands...");

    // strict: one broken pack fails the reload instead of being silently dropped
    let cmds = match commands::parse_commands_strict() {
        Ok(c) => c,
        Err(e) => {
            error!("Failed to reload commands, keeping current ones: {}", e);
            ipc::send(IpcEvent::CommandsReloadFailed { message: e });
            ipc::send(IpcEvent::Idle);
            return;
        }
    };

    if let Err(e) = rt.block_on(intent::reload(&cmds)) {
        // classification is now off until a reload succeeds (see intent::reload),
        // so the fuzzy fallback handles the new list on its own
        error!("Intent classifier reload failed, using fuzzy matching only: {}", e);
        ipc::send(IpcEvent::Error { message: format!("Intent classifier reload failed, using fuzzy matching only: {}", e) });
    }

    let count: usize = cmds.iter().map(|c| c.commands.len()).sum();
    info!("Commands reloaded. Count: {}, List: {:?}", count, commands::list_paths(&cmds));
    jarvis_core::set_commands_list(cmds);

    ipc::send(IpcEvent::CommandsReloaded { count });
    ipc::send(IpcEvent::Idle);
}


pub fn close(code: i32) {
    info!("Closing application.");
    if code != 0 && std::env::var_os("JARVIS_NO_ERROR_DIALOG").is_none() {
        show_startup_error();
    }
    voices::play_goodbye();
    ipc::send(IpcEvent::Stopping);
    std::process::exit(code);
}
// jarvis-app has no console window, so a failed start would otherwise look
// like "nothing happens". Tell the user where the log is.
#[cfg(windows)]
fn show_startup_error() {
    use std::os::windows::ffi::OsStrExt;
    use winapi::um::winuser::{MessageBoxW, MB_ICONERROR, MB_OK};

    let log = jarvis_core::APP_LOG_DIR
        .get()
        .map(|d| d.join(config::LOG_FILE_NAME).display().to_string())
        .unwrap_or_else(|| config::LOG_FILE_NAME.to_string());
    let text = format!(
        "Jarvis не смог запуститься.\nJarvis failed to start.\n\nПодробности / details:\n{}",
        log
    );
    let wide = |s: &str| -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    };
    let (text, title) = (wide(&text), wide("Jarvis"));
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(not(windows))]
fn show_startup_error() {}
