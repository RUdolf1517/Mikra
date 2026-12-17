mod cache;
mod config;
mod languages;
mod layout;
mod monitor;
mod speech;
mod suggest;
mod translate;
mod updates;
mod voices;

use config::{Config, Key, Language, Paths};
use monitor::{Monitor, Status};
use speech::{Job, Speech};
use std::{
    cell::RefCell,
    ffi::{c_char, c_int, c_void, CStr, CString},
    fs,
    process::{Command, ExitCode},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::TryRecvError,
        Arc,
    },
    time::SystemTime,
};
use suggest::{Dictionary, Suggestion};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::*;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::*;

const MAX_BYTES: usize = 16384;

struct Playing {
    job: Job,
    revision: u64,
}

struct App {
    paths: Paths,
    config_mtime: Option<SystemTime>,
    config_tick: u8,
    config: Config,
    dictionary: Dictionary,
    speech: Speech,
    warmup: Option<Arc<AtomicBool>>,
    translator: translate::Session,
    translate_status: String,
    text: String,
    caret: usize,
    revision: u64,
    suggestions: Vec<Suggestion>,
    selected: usize,
    playing: Option<Playing>,
    typing_job: Option<Job>,
    pending_typing_clicks: usize,
    monitor: Monitor,
    monitor_status: Status,
    notice: String,
    updates: updates::Checker,
}

fn draw_rows<'a>(items: impl Iterator<Item = &'a str>, selected: usize) {
    let values: Vec<_> = items
        .map(|value| CString::new(value).expect("validated label"))
        .collect();
    let pointers: Vec<_> = values.iter().map(|value| value.as_ptr()).collect();
    unsafe { ui_rows(pointers.as_ptr(), pointers.len(), selected) };
}

fn config_modified(paths: &Paths) -> Option<SystemTime> {
    fs::metadata(&paths.config)
        .and_then(|meta| meta.modified())
        .ok()
}

fn truncate_preview(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn input_inserts_text(old: &str, new: &str) -> bool {
    let common_bytes: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let (old, new) = (&old[common_bytes..], &new[common_bytes..]);
    let suffix_bytes: usize = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    new.len() > suffix_bytes
}

impl App {
    fn update_hint(&self) {
        let hint = CString::new(format!(
            "{} settings · {} monitor · {}/{} layout (word/line)",
            self.config.keys[7], self.config.keys[6], self.config.keys[8], self.config.keys[9]
        ))
        .unwrap();
        unsafe { ui_hint(hint.as_ptr()) };
    }

    fn restart_warmup(&mut self) {
        if let Some(cancel) = self.warmup.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        if self.config.cache_warmup {
            self.warmup = self.speech.spawn_warmup(self.config.warmup_texts());
        }
    }

    fn reload_config_if_changed(&mut self) {
        let mtime = config_modified(&self.paths);
        if mtime == self.config_mtime {
            return;
        }
        self.config_mtime = mtime;
        let next = match Config::load(&self.paths) {
            Ok(config) => config,
            Err(error) => {
                self.notice(&error);
                return;
            }
        };
        let dictionary = match Dictionary::load(&next) {
            Ok(dictionary) => dictionary,
            Err(error) => {
                self.notice(&error);
                return;
            }
        };
        let hotkey_changed = next.hotkey != self.config.hotkey;
        self.speech = Speech::new(&next, &self.paths);
        self.dictionary = dictionary;
        if next.update_interval_hours != self.config.update_interval_hours {
            self.updates =
                updates::Checker::new(self.paths.config.clone(), next.update_interval_hours);
        }
        let reroute = self.monitor_status.active() && next.device != self.config.device;
        self.config = next;
        if reroute {
            self.monitor.stop();
            self.monitor_status = self.monitor.start(&self.config);
        }
        if !self.config.typing_sound {
            self.cancel_typing_clicks();
        }
        self.restart_warmup();
        self.update_hint();
        if hotkey_changed {
            self.register_hotkey();
        } else {
            self.notice.clear();
        }
        self.selected = 0;
        self.refresh();
    }

    fn register_hotkey(&mut self) {
        let hotkey = self.config.hotkey;
        let result = unsafe { ui_hotkey(hotkey.code, hotkey.mods) };
        self.notice = match result {
            0 => format!("Shortcut {hotkey} is already in use; change hotkey in config.conf."),
            ..=-1 => format!("Could not register {hotkey}. Check the desktop shortcut service."),
            _ => String::new(),
        };
    }

    fn play_pending_clicks(&mut self) {
        if self.typing_job.is_some() || self.pending_typing_clicks == 0 {
            return;
        }
        let count = self.pending_typing_clicks.min(16);
        match self.speech.submit_typing_cue(count) {
            Ok(job) => {
                self.pending_typing_clicks -= count;
                self.typing_job = Some(job);
            }
            Err(error) => {
                self.pending_typing_clicks = 0;
                self.notice(&error);
            }
        }
    }

    fn cancel_typing_clicks(&mut self) {
        self.pending_typing_clicks = 0;
        self.typing_job = None;
    }

    fn update(&mut self, text: &str, caret: usize) {
        if !text.is_char_boundary(caret) || (text == self.text && caret == self.caret) {
            return;
        }
        if text != self.text {
            let previous = std::mem::replace(&mut self.text, text.to_owned());
            self.revision = self.revision.wrapping_add(1);
            if self.notice != "Speaking…" {
                self.notice.clear();
            }
            if self.config.typing_sound
                && self.playing.is_none()
                && input_inserts_text(&previous, text)
            {
                self.pending_typing_clicks = self.pending_typing_clicks.saturating_add(1);
                self.play_pending_clicks();
            }
        }
        self.caret = caret;
        self.selected = 0;
        self.refresh();
    }

    fn refresh(&mut self) {
        let mut needs_translation = false;
        match translate::parse_command(&self.text) {
            translate::Command::None => {
                self.translate_status.clear();
                self.suggestions = self.dictionary.options(
                    &self.text,
                    self.caret,
                    self.config.suggestions,
                    self.config.language,
                );
            }
            translate::Command::Incomplete { typed_code } => {
                self.suggestions = translate::prefix_completions(
                    typed_code,
                    self.config.suggestions,
                    self.text.len(),
                );
                self.translate_status = "Target language: >ru, >en, >he, >de, >es, >fr".into();
            }
            translate::Command::InvalidCode { code } => {
                self.suggestions =
                    translate::prefix_completions("", self.config.suggestions, self.text.len());
                self.translate_status = if code.is_empty() {
                    "Specify a target language after > (ru, en, he, de, es, fr).".into()
                } else {
                    format!("Unknown target language {code:?}. Supported: ru, en, he, de, es, fr.")
                };
            }
            translate::Command::Target {
                language,
                body,
                body_offset,
            } => {
                let raw_caret = self.caret.saturating_sub(body_offset).min(body.len());
                let body_caret = if body.is_char_boundary(raw_caret) {
                    raw_caret
                } else {
                    0
                };
                let mut suggestions: Vec<Suggestion> = self
                    .dictionary
                    .options(
                        body,
                        body_caret,
                        self.config.suggestions,
                        self.config.language,
                    )
                    .into_iter()
                    .map(|item| Suggestion {
                        text: item.text,
                        range: (item.range.start + body_offset)..(item.range.end + body_offset),
                    })
                    .collect();

                let label = translate::language_label(language);
                let trimmed = body.trim();
                if trimmed.is_empty() {
                    if !self.text.ends_with(char::is_whitespace) {
                        let with_space = format!(">{} ", language.code());
                        suggestions.insert(
                            0,
                            Suggestion {
                                text: with_space,
                                range: 0..self.text.len(),
                            },
                        );
                        suggestions.truncate(self.config.suggestions);
                    }
                    self.translate_status = format!("Target: {label} — enter text to speak");
                } else {
                    let source = self
                        .config
                        .trigger_for(trimmed)
                        .unwrap_or(trimmed)
                        .to_owned();
                    if source.len() > MAX_BYTES {
                        self.translate_status =
                            "Text is too long. Enter up to 16 KiB of UTF-8 text.".into();
                    } else if translate::already_in_target(language, &source, self.config.language)
                        || self.translator.is_known_target(language, &source)
                    {
                        self.translate_status = format!(
                            "Target: {label} — \u{2068}{}\u{2069}",
                            truncate_preview(&source)
                        );
                    } else if !self.config.translate {
                        self.translate_status = format!(
                            "Target: {label} — network translation is off (`mikra translate enable` or translate = true)"
                        );
                    } else {
                        needs_translation = true;
                        match self.translator.lookup(language, &source) {
                            translate::Lookup::Ready(translated) => {
                                let editable = format!(">{} {translated}", language.code());
                                if editable != self.text {
                                    suggestions.retain(|item| item.text != editable);
                                    suggestions.insert(
                                        0,
                                        Suggestion {
                                            text: editable,
                                            range: 0..self.text.len(),
                                        },
                                    );
                                    suggestions.truncate(self.config.suggestions);
                                }
                                self.translate_status = format!(
                                    "{label} → \u{2068}{}\u{2069}  (Tab edit · Enter speak)",
                                    truncate_preview(&translated)
                                );
                            }
                            translate::Lookup::Pending => {
                                self.translate_status = format!("Target: {label} · translating…");
                            }
                            translate::Lookup::Failed(error) => {
                                self.translate_status = format!("Target: {label} — {error}");
                            }
                        }
                    }
                }
                self.suggestions = suggestions;
            }
        }
        if !needs_translation {
            self.translator.cancel_queued();
        }
        self.selected = self.selected.min(self.suggestions.len().saturating_sub(1));
        self.render();
        self.render_status();
    }

    fn render(&self) {
        draw_rows(
            self.suggestions.iter().map(|row| row.text.as_str()),
            self.selected,
        );
    }

    fn notice(&mut self, message: &str) {
        self.notice = message.to_owned();
        self.render_status();
    }

    fn render_status(&self) {
        let audio = self.monitor_status.message();
        let preview = if self.translate_status.is_empty() {
            self.config
                .trigger_for(&self.text)
                .map(|text| format!("Will speak: \u{2068}{}\u{2069}", truncate_preview(text)))
        } else {
            Some(self.translate_status.clone())
        };
        let update = if self.text.is_empty() && self.playing.is_none() {
            self.updates.notice.as_str()
        } else {
            ""
        };
        let combined = [
            update,
            self.notice.as_str(),
            audio,
            preview.as_deref().unwrap_or(""),
        ]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
        if let Ok(text) = CString::new(combined) {
            unsafe { ui_status(text.as_ptr()) };
        }
    }

    fn set_field(&self) {
        let text = CString::new(self.text.as_str()).expect("validated text");
        unsafe { ui_set_text(text.as_ptr(), self.caret) };
    }

    fn toggle_monitor(&mut self) {
        if self.monitor_status.active() {
            self.monitor.stop();
            self.monitor_status = Status::Off;
            self.notice("Microphone monitor off");
        } else {
            self.monitor_status = self.monitor.start(&self.config);
            self.notice("");
        }
    }

    fn switch_layout(&mut self, whole: bool) {
        if let Some((text, caret)) =
            layout::switch(&self.text, self.caret, whole, self.config.layout_pair)
        {
            if text.len() > MAX_BYTES {
                self.notice("Changing the layout would exceed 16 KiB.");
                return;
            }
            self.text = text;
            self.caret = caret;
            self.revision = self.revision.wrapping_add(1);
            self.selected = 0;
            self.notice.clear();
            self.set_field();
            self.refresh();
        }
    }

    fn accept(&mut self) {
        let Some(suggestion) = self.suggestions.get(self.selected) else {
            return;
        };
        if self.text.len() - suggestion.range.len() + suggestion.text.len() > MAX_BYTES {
            self.notice("The suggestion would make the text too long.");
            return;
        }
        self.caret = suggestion.range.start + suggestion.text.len();
        self.text
            .replace_range(suggestion.range.clone(), &suggestion.text);
        self.revision = self.revision.wrapping_add(1);
        self.selected = 0;
        self.set_field();
        self.refresh();
    }

    fn start_speaking(&mut self, spoken: String, forced: Option<Language>) {
        if spoken.len() > MAX_BYTES {
            self.notice("Text is too long. Enter up to 16 KiB of UTF-8 text.");
            return;
        }
        let cue = self.typing_job.take();
        self.pending_typing_clicks = 0;
        let previous = self.playing.take().map(|playing| playing.job);
        match self
            .speech
            .submit_with_language(spoken, forced, previous, cue)
        {
            Ok(job) => {
                self.playing = Some(Playing {
                    job,
                    revision: self.revision,
                });
                self.notice("Speaking…");
                unsafe { ui_hide() };
            }
            Err(error) => self.notice(&error),
        }
    }

    fn submit(&mut self) {
        let raw = self.text.trim();
        if raw.is_empty() {
            return;
        }
        match translate::parse_command(&self.text) {
            translate::Command::None => {
                let expanded = self.config.trigger_for(raw);
                let spoken = expanded.unwrap_or(raw);
                if spoken.len() > MAX_BYTES {
                    self.notice(if expanded.is_some() {
                        "The prepared text exceeds 16 KiB of UTF-8 text."
                    } else {
                        "Text is too long. Enter up to 16 KiB of UTF-8 text."
                    });
                    return;
                }
                self.start_speaking(spoken.to_owned(), None);
            }
            translate::Command::Incomplete { .. } => {
                self.notice("Specify a target language and text, for example `>en Привет!`.");
            }
            translate::Command::InvalidCode { code } => {
                if code.is_empty() {
                    self.notice("Specify a target language after > (ru, en, he, de, es, fr).");
                } else {
                    self.notice(&format!(
                        "Unknown target language {code:?}. Supported: ru, en, he, de, es, fr."
                    ));
                }
            }
            translate::Command::Target { language, body, .. } => {
                let trimmed = body.trim();
                if trimmed.is_empty() {
                    self.notice(&format!(
                        "Enter text after >{} to translate or speak.",
                        language.code()
                    ));
                    return;
                }
                let source = self
                    .config
                    .trigger_for(trimmed)
                    .unwrap_or(trimmed)
                    .to_owned();
                if source.len() > MAX_BYTES {
                    self.notice("Text is too long. Enter up to 16 KiB of UTF-8 text.");
                    return;
                }
                if translate::already_in_target(language, &source, self.config.language)
                    || self.translator.is_known_target(language, &source)
                {
                    self.start_speaking(source, Some(language));
                    return;
                }
                if !self.config.translate {
                    self.notice(
                        "Network translation is disabled. Set translate = true in config.conf or run `mikra translate enable`.",
                    );
                    return;
                }
                if let Some(translated) =
                    self.translator.cached(language, &source).map(str::to_owned)
                {
                    self.start_speaking(translated, Some(language));
                    return;
                }
                // Keep the draft editable while the background request completes.
                self.selected = 0;
                self.translator.request_now(language, &source);
                self.refresh();
            }
        }
    }

    fn poll(&mut self, visible: bool) {
        self.config_tick = self.config_tick.wrapping_add(1);
        if self.config_tick & 15 == 0 || (visible && self.translator.has_queued()) {
            self.reload_config_if_changed();
        }
        if let Some(job) = &self.typing_job {
            match job.result.try_recv() {
                Err(TryRecvError::Empty) => {}
                Ok(Err(error)) if error != "Speech cancelled" => {
                    self.typing_job = None;
                    self.pending_typing_clicks = 0;
                    self.notice(&error);
                }
                Ok(_) | Err(TryRecvError::Disconnected) => {
                    self.typing_job = None;
                }
            }
        }
        self.play_pending_clicks();
        if self.translator.poll(visible) {
            self.refresh();
        }
        if self.updates.poll() {
            self.render_status();
        }
        if self.monitor_status.active() {
            if let Some(next) = self
                .monitor
                .poll()
                .filter(|next| *next != self.monitor_status)
            {
                self.monitor_status = next;
                self.render_status();
            }
        }
        let Some(playing) = &self.playing else { return };
        let result = match playing.job.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The speech worker exited unexpectedly.".into()),
            Ok(result) => result,
        };
        let version = playing.revision;
        self.playing = None;
        match result {
            Ok(()) => {
                if self.notice == "Speaking…" {
                    self.notice("");
                }
                if version == self.revision {
                    self.text.clear();
                    self.caret = 0;
                    self.selected = 0;
                    self.set_field();
                    self.refresh();
                }
            }
            Err(error) => {
                self.notice(&error);
                unsafe { ui_show() };
            }
        }
    }
}

fn with_app<R>(state: *const c_void, f: impl FnOnce(&mut App) -> R) -> Option<R> {
    if state.is_null() {
        return None;
    }
    let cell = unsafe { &*state.cast::<RefCell<App>>() };
    let mut guard = cell.try_borrow_mut().ok()?;
    Some(f(&mut guard))
}

fn mikra_ready(state: *const c_void) {
    with_app(state, |state| {
        #[cfg(target_os = "linux")]
        state.register_hotkey();
        state.restart_warmup();
        state.update_hint();
        state.refresh();
        if state.config.monitor_on_start {
            state.toggle_monitor();
        }
    });
}

fn mikra_change(state: *const c_void, text: *const c_char, caret: usize) {
    if text.is_null() {
        return;
    }
    with_app(state, |state| {
        let text = unsafe { CStr::from_ptr(text) };
        if let Ok(text) = text.to_str() {
            state.update(text, caret);
        }
    });
}

fn mikra_key(state: *const c_void, code: u32, mods: u32) -> c_int {
    with_app(state, |state| {
        let key = Key { code, mods };
        let Some(action) = state.config.keys.iter().position(|&binding| binding == key) else {
            return 0;
        };
        match action {
            0 | 1 => {
                let count = state.suggestions.len();
                if count != 0 {
                    let step = if action == 0 { count - 1 } else { 1 };
                    state.selected = (state.selected + step) % count;
                    state.render();
                }
            }
            2 => state.accept(),
            8 | 9 => state.switch_layout(action == 9),
            3 => state.submit(),
            4 => {
                state.cancel_typing_clicks();
                unsafe { ui_hide() };
            }
            5 => unsafe { ui_quit() },
            6 => state.toggle_monitor(),
            7 => match open_settings() {
                Ok(()) => unsafe { ui_hide() },
                Err(error) => state.notice(&error),
            },
            _ => unreachable!(),
        }
        1
    })
    .unwrap_or(0)
}

fn mikra_tick(state: *const c_void, visible: c_int) {
    with_app(state, |app| app.poll(visible != 0));
}

const USAGE: &str = if cfg!(target_os = "linux") {
    "Usage: mikra [check [--audio] | toggle | updates [install|open|later|skip] | languages | voices | cache | translate | typing | settings] [-i] [-h] [-V] [--check-deps]"
} else {
    "Usage: mikra [check [--audio] | updates [install|open|later|skip] | languages | voices | cache | translate | typing | settings] [-i] [-h] [-V] [--check-deps]"
};

fn usage() -> Result<(), String> {
    Err(USAGE.into())
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let Some(first) = args.next() else {
        return run_app(false);
    };
    match first.as_str() {
        "-i" | "--info" => return info(),
        "-h" | "--help" | "help" => {
            help();
            return Ok(());
        }
        "-V" | "--version" => {
            println!("mikra {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        "--check-deps" => return check_deps(),
        _ => {}
    }
    let rest: Vec<String> = args.collect();

    match first.as_str() {
        "check" if rest.is_empty() => run_check(false),
        "check" if rest == ["--audio"] => run_check(true),
        "toggle" if cfg!(target_os = "linux") && rest.is_empty() => run_app(false),
        "--background" if cfg!(target_os = "linux") && rest.is_empty() => run_app(true),
        "updates" if rest.len() <= 1 => {
            updates::command(&Paths::resolve()?.config, rest.first().map(String::as_str))
        }
        "languages" => languages::command(&Paths::resolve()?, &rest),
        "voices" => voices::command(&rest),
        "cache" => cache::command(&Paths::resolve()?, &rest),
        "translate" => translate::command(&Paths::resolve()?, EXAMPLE_CONFIG, &rest),
        "typing" => speech::typing_command(&Paths::resolve()?, EXAMPLE_CONFIG, &rest),
        "settings" if rest.is_empty() => open_settings(),
        _ => usage(),
    }
}

#[cfg(target_os = "linux")]
const PIPEWIRE_CONF: &str = include_str!("../packaging/mikra.pipewire.conf");

#[cfg(target_os = "linux")]
const LEGACY_PIPEWIRE_CONF: &str = r#"context.objects = [
  { factory = adapter
    args = {
      factory.name = support.null-audio-sink
      node.name = mikra_sink
      node.description = "Mikra Speech"
      media.class = "Audio/Sink"
      audio.position = [ MONO ]
      priority.session = 1
    }
  }
]

context.modules = [
  { name = libpipewire-module-loopback
    args = {
      audio.position = [ MONO ]
      capture.props = {
        node.name = mikra_capture
        target.object = mikra_sink
        stream.capture.sink = true
        node.passive = true
        node.dont-reconnect = true
      }
      playback.props = {
        node.name = mikra_microphone
        node.description = "Mikra Microphone"
        media.class = "Audio/Source"
        priority.session = 1
      }
    }
  }
]"#;

#[cfg(target_os = "linux")]
fn upgrade_legacy_pipewire_conf(paths: &Paths) -> Option<std::path::PathBuf> {
    let config_root = paths.config.parent()?.parent()?;
    let conf_path = config_root.join("pipewire/pipewire.conf.d/90-mikra.conf");
    let existing = fs::read_to_string(&conf_path).ok()?;
    if existing.trim() != LEGACY_PIPEWIRE_CONF.trim() {
        return None;
    }
    fs::write(&conf_path, PIPEWIRE_CONF).ok()?;
    Some(conf_path)
}

#[cfg(target_os = "linux")]
fn ensure_desktop_integration(paths: &Paths) {
    let _ = upgrade_legacy_pipewire_conf(paths);
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(exe_str) = exe.to_str() else {
        return;
    };
    let quoted = if exe_str.contains([' ', '\t', '"', '\\']) {
        format!("\"{}\"", exe_str.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        exe_str.to_owned()
    };

    if let Some(user_data) = Paths::user_data() {
        if let Some(apps_dir) = user_data.parent().map(|share| share.join("applications")) {
            let desktop_path = apps_dir.join("io.github.rudolf1517.Mikra.desktop");
            let desktop = format!(
                "[Desktop Entry]\nType=Application\nName=Mikra\nComment=Speak typed text into a virtual microphone\nExec={quoted} toggle\nTerminal=false\nStartupNotify=false\nCategories=Utility;AudioVideo;Accessibility;\n"
            );
            if fs::read_to_string(&desktop_path).ok().as_deref() != Some(desktop.as_str()) {
                let _ = fs::create_dir_all(&apps_dir);
                let _ = fs::write(&desktop_path, desktop);
            }
        }
    }

    if let Some(config_root) = paths.config.parent().and_then(std::path::Path::parent) {
        let autostart_dir = config_root.join("autostart");
        let autostart_path = autostart_dir.join("io.github.rudolf1517.Mikra.desktop");
        if !autostart_path.exists() {
            let autostart = format!(
                "[Desktop Entry]\nType=Application\nName=Mikra\nComment=Keep Mikra global shortcut active in the background\nExec={quoted} --background\nTerminal=false\nStartupNotify=false\nX-KDE-autostart-phase=2\n"
            );
            let _ = fs::create_dir_all(&autostart_dir);
            let _ = fs::write(&autostart_path, autostart);
        }
    }
}

fn run_app(background: bool) -> Result<(), String> {
    #[cfg(not(target_os = "linux"))]
    let _ = background;
    let paths = Paths::resolve()?;
    #[cfg(target_os = "linux")]
    ensure_desktop_integration(&paths);
    let config_mtime = config_modified(&paths);
    let config = Config::load(&paths)?;
    let dictionary = Dictionary::load(&config)?;
    let speech = Speech::new(&config, &paths);
    let updates = updates::Checker::new(paths.config.clone(), config.update_interval_hours);
    let width = config.width;
    // Both native panels allocate labels once. Keep spare rows hidden until needed.
    let rows = config::MAX_SUGGESTIONS as u32;
    let hotkey_code = config.hotkey.code;
    let hotkey_mods = config.hotkey.mods;
    let app = RefCell::new(App {
        paths,
        config_mtime,
        config_tick: 0,
        updates,
        config,
        dictionary,
        speech,
        warmup: None,
        translator: translate::Session::new(),
        translate_status: String::new(),
        text: String::new(),
        caret: 0,
        revision: 0,
        suggestions: Vec::new(),
        selected: 0,
        playing: None,
        typing_job: None,
        pending_typing_clicks: 0,
        monitor: Monitor::new(),
        monitor_status: Status::Off,
        notice: String::new(),
    });
    let code = unsafe {
        ui_run(
            std::ptr::from_ref(&app).cast_mut().cast(),
            width,
            rows,
            hotkey_code,
            hotkey_mods,
            c_int::from(background),
        )
    };
    let mut app = app.into_inner();
    if let Some(cancel) = app.warmup.take() {
        cancel.store(true, Ordering::Relaxed);
    }
    if let Some(cue) = app.typing_job.take() {
        cue.cancel_and_wait();
    }
    app.monitor.shutdown();
    if let Some(Playing { job, .. }) = app.playing.take() {
        job.cancel_and_wait();
    }
    if code == 0 {
        Ok(())
    } else {
        Err(format!("Could not run the desktop interface ({code})."))
    }
}

fn run_check(audio: bool) -> Result<(), String> {
    let paths = Paths::resolve()?;
    #[cfg(target_os = "linux")]
    if let Some(conf_path) = upgrade_legacy_pipewire_conf(&paths) {
        println!(
            "Updated {} — restart PipeWire with: systemctl --user restart pipewire pipewire-pulse wireplumber",
            conf_path.display()
        );
    }
    let config = Config::load(&paths)?;
    let speech = Speech::new(&config, &paths);
    println!("Configuration:   {}", paths.config.display());
    println!("Data directory:  {}", paths.data.display());
    println!("Cache directory: {}", paths.cache.display());
    if audio {
        speech.test_output()
    } else {
        speech.check()
    }
}

fn info() -> Result<(), String> {
    println!(
        "Mikra {} — typed text to speech on a virtual microphone",
        env!("CARGO_PKG_VERSION")
    );
    println!("Homepage: https://github.com/RUdolf1517/Mikra");
    println!("License:  MIT");
    println!("Platform: macOS (Apple Silicon) · Fedora x86_64 (KDE Plasma, Wayland)");
    println!("Speech:   macOS say · Piper neural TTS / RHVoice / eSpeak NG");
    println!();
    println!(
        "Commands: check · updates · languages · voices · cache · translate · typing · settings"
    );
    println!("Flags:    -i/--info · -h/--help · -V/--version · --check-deps");
    Ok(())
}

fn help() {
    println!("{USAGE}");
    println!();
    println!("Commands:");
    println!("  (no args)                        Run Mikra and show the panel");
    println!("  check                            Validate paths, voices and the audio target");
    println!("  check --audio                    Send a short voice test to the configured output");
    #[cfg(target_os = "linux")]
    println!("  toggle                           Show or hide the panel");
    println!("  updates [install|open|later|skip] Check or manage release updates");
    println!("  languages [install|remove CODE]  Manage extra language packs (de, es, fr, he)");
    println!("  voices [list|install NAME...]    List or install speech voices");
    println!("  cache [status|clear|warm]        Inspect, clear or warm the speech cache");
    println!("  translate [status|enable|disable] Manage >code translation consent");
    println!("  typing [status|enable|disable|test] Manage or test the typing indicator");
    println!("  settings                         Open the configuration file in your editor");
    println!();
    println!("Flags:");
    println!("  -i, --info        What Mikra is and what it promises");
    println!("  -V, --version     Version, one line");
    println!("  -h, --help        This text");
    println!("  --check-deps      External programs Mikra needs at run time");
}

fn check_deps() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let needed: &[(&str, &[&str])] = &[("say", &["-v", "?"]), ("curl", &["--version"])];
    #[cfg(target_os = "linux")]
    let needed: &[(&str, &[&str])] = &[
        ("espeak-ng", &["--version"]),
        ("pw-play", &["--version"]),
        ("pactl", &["--version"]),
        ("xdg-open", &["--help"]),
        ("curl", &["--version"]),
    ];
    println!("External programs Mikra uses at run time:");
    for (program, arguments) in needed {
        let ok = Command::new(program)
            .args(*arguments)
            .output()
            .is_ok_and(|output| output.status.success());
        let status = if ok { "ok  " } else { "MISS" };
        println!("  {status}  {program}");
    }
    #[cfg(target_os = "macos")]
    println!("\nThe BlackHole 2ch virtual audio driver must be installed separately.");
    #[cfg(target_os = "linux")]
    println!("\nPipeWire and the Mikra microphone configuration must be enabled separately.");
    Ok(())
}

const EXAMPLE_CONFIG: &str = include_str!("../packaging/config.conf");

fn open_settings() -> Result<(), String> {
    let paths = Paths::resolve()?;
    if !paths.config.exists() {
        if let Some(parent) = paths.config.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        fs::write(&paths.config, EXAMPLE_CONFIG)
            .map_err(|error| format!("{}: {error}", paths.config.display()))?;
        println!("Created configuration file: {}", paths.config.display());
    }
    println!("Opening settings: {}", paths.config.display());
    #[cfg(target_os = "macos")]
    {
        let opened = Command::new("/usr/bin/open")
            .arg("-t")
            .arg(&paths.config)
            .status()
            .map_err(|error| format!("Could not open the settings file (open): {error}"))?;
        if opened.success() {
            return Ok(());
        }
        let fallback = Command::new("/usr/bin/open")
            .arg("-e")
            .arg(&paths.config)
            .status()
            .map_err(|error| format!("Could not open the settings file (open): {error}"))?;
        if !fallback.success() {
            return Err("Opening the settings file with TextEdit failed.".into());
        }
    }
    #[cfg(target_os = "linux")]
    {
        let status = Command::new("xdg-open")
            .arg(&paths.config)
            .status()
            .map_err(|error| format!("Could not open the settings file (xdg-open): {error}"))?;
        if !status.success() {
            return Err("Opening the settings file with xdg-open failed.".into());
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Mikra: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        input_inserts_text, mikra_change, mikra_key, mikra_ready, mikra_tick, translate,
        truncate_preview, updates, App, Config, Dictionary, Monitor, Paths, Speech, Status,
        EXAMPLE_CONFIG,
    };
    use std::{
        cell::RefCell,
        ffi::{c_void, CString},
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn truncates_long_previews_cleanly() {
        assert_eq!(truncate_preview("Привет!"), "Привет!");
        let long = "а".repeat(165);
        let preview = truncate_preview(&long);
        assert_eq!(preview.chars().count(), 161);
        assert!(preview.ends_with('…'));
    }

    #[test]
    fn detects_insertion_including_spaces_and_replacements() {
        for (old, new) in [
            ("", "П"),
            ("П", "Пр"),
            ("a", "a "),
            ("кот", "коты"),
            ("кот", "кит"),
        ] {
            assert!(input_inserts_text(old, new), "{old:?} → {new:?}");
        }
        for (old, new) in [("кот", ""), ("кот", "кт"), ("кот", "кот")] {
            assert!(!input_inserts_text(old, new), "{old:?} → {new:?}");
        }
    }

    #[test]
    fn bundled_example_config_parses_with_new_defaults() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "mikra-main-cfg-test-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let config_path = dir.join("config.conf");
        fs::write(&config_path, EXAMPLE_CONFIG).unwrap();
        let paths = Paths {
            config: config_path,
            data: PathBuf::from("data"),
            cache: dir.join("cache"),
        };
        let config = Config::load(&paths).unwrap();
        assert!(!config.translate);
        assert_eq!(config.cache_mb, 64);
        assert!(!config.cache_warmup);
        assert!(!config.typing_sound);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ffi_callbacks_ignore_null_and_reentrant_borrows() {
        mikra_ready(std::ptr::null_mut());
        mikra_change(std::ptr::null_mut(), std::ptr::null(), 0);
        assert_eq!(mikra_key(std::ptr::null_mut(), 0xff1b, 0), 0);
        mikra_tick(std::ptr::null_mut(), 0);

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mikra-ffi-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let config_path = dir.join("config.conf");
        fs::write(&config_path, EXAMPLE_CONFIG).unwrap();
        let paths = Paths {
            config: config_path.clone(),
            data: PathBuf::from("data"),
            cache: dir.join("cache"),
        };
        let config = Config::load(&paths).unwrap();
        let dictionary = Dictionary::load(&config).unwrap();
        let speech = Speech::new(&config, &paths);
        let updates = updates::Checker::new(config_path, 0);
        let app = RefCell::new(App {
            paths,
            config_mtime: None,
            config_tick: 0,
            updates,
            config,
            dictionary,
            speech,
            warmup: None,
            translator: translate::Session::new(),
            translate_status: String::new(),
            text: String::new(),
            caret: 0,
            revision: 0,
            suggestions: Vec::new(),
            selected: 0,
            playing: None,
            typing_job: None,
            pending_typing_clicks: 0,
            monitor: Monitor::new(),
            monitor_status: Status::Off,
            notice: String::new(),
        });
        let raw: *mut c_void = std::ptr::from_ref(&app).cast_mut().cast();
        let active = app.borrow_mut();
        let sample = CString::new("привет").unwrap();
        mikra_change(raw, sample.as_ptr(), sample.as_bytes().len());
        assert_eq!(mikra_key(raw, 0xff1b, 0), 0);
        mikra_tick(raw, 1);
        drop(active);
        assert!(app.borrow().text.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
