mod config;
mod languages;
mod monitor;
mod speech;
mod suggest;
mod updates;
mod voices;

use config::{Config, Key, Paths};
use monitor::{Monitor, Status};
use speech::{Job, Speech};
use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    fs,
    process::{Command, ExitCode},
    sync::mpsc::TryRecvError,
    time::SystemTime,
};
use suggest::{Dictionary, Suggestion};

extern "C" {
    fn ui_run(
        state: *mut c_void,
        width: u32,
        rows: u32,
        hotkey: u32,
        modifiers: u32,
        background: c_int,
    ) -> c_int;
    fn ui_hotkey(hotkey: u32, modifiers: u32) -> c_int;
    fn ui_rows(items: *const *const c_char, count: usize, selected: usize);
    fn ui_status(text: *const c_char);
    fn ui_hint(text: *const c_char);
    fn ui_set_text(text: *const c_char, caret: usize);
    fn ui_show();
    fn ui_hide();
    fn ui_quit();
}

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
    text: String,
    caret: usize,
    revision: u64,
    suggestions: Vec<Suggestion>,
    selected: usize,
    playing: Option<Playing>,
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

impl App {
    fn update_hint(&self) {
        let hint = CString::new(format!(
            "{} settings · {} monitor",
            self.config.keys[7], self.config.keys[6]
        ))
        .unwrap();
        unsafe { ui_hint(hint.as_ptr()) };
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
        self.speech = Speech::new(&next);
        self.dictionary = dictionary;
        self.config = next;
        self.update_hint();
        if hotkey_changed
            && unsafe { ui_hotkey(self.config.hotkey.code, self.config.hotkey.mods) } == 0
        {
            self.notice = format!(
                "Shortcut {} is already in use; change hotkey in config.conf.",
                self.config.hotkey
            );
        } else {
            self.notice.clear();
        }
        self.selected = 0;
        self.refresh();
    }

    fn update(&mut self, text: &str, caret: usize) {
        if !text.is_char_boundary(caret) || (text == self.text && caret == self.caret) {
            return;
        }
        if text != self.text {
            self.revision = self.revision.wrapping_add(1);
            self.text.clear();
            self.text.push_str(text);
        }
        self.caret = caret;
        self.selected = 0;
        self.refresh();
    }

    fn refresh(&mut self) {
        self.suggestions = self.dictionary.options(
            &self.text,
            self.caret,
            self.config.suggestions,
            self.config.language,
        );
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
        let preview = self.config.trigger_for(&self.text).map(|text| {
            let mut chars = text.chars();
            let mut preview = format!(
                "Will speak: \u{2068}{}",
                chars.by_ref().take(160).collect::<String>()
            );
            if chars.next().is_some() {
                preview.push('…');
            }
            preview.push('\u{2069}');
            preview
        });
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

    fn submit(&mut self) {
        let text = self.text.trim();
        if text.is_empty() {
            return;
        }
        let expanded = self.config.trigger_for(text);
        let spoken = expanded.unwrap_or(text);
        if spoken.len() > MAX_BYTES {
            self.notice(if expanded.is_some() {
                "The prepared text exceeds 16 KiB of UTF-8 text."
            } else {
                "Text is too long. Enter up to 16 KiB of UTF-8 text."
            });
            return;
        }
        let previous = self.playing.take().map(|playing| playing.job);
        match self.speech.submit(spoken.into(), previous) {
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

    fn poll(&mut self) {
        self.config_tick = self.config_tick.wrapping_add(1);
        if self.config_tick & 15 == 0 {
            self.reload_config_if_changed();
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

#[no_mangle]
extern "C" fn mikra_ready(state: *mut App) {
    let state = unsafe { &mut *state };
    #[cfg(target_os = "linux")]
    if unsafe { ui_hotkey(state.config.hotkey.code, state.config.hotkey.mods) } == 0 {
        state.notice = format!(
            "Shortcut {} is already in use; change hotkey in config.conf.",
            state.config.hotkey
        );
    }
    state.update_hint();
    state.refresh();
    if state.config.monitor_on_start {
        state.toggle_monitor();
    }
}

#[no_mangle]
extern "C" fn mikra_change(state: *mut App, text: *const c_char, caret: usize) {
    let state = unsafe { &mut *state };
    let text = unsafe { CStr::from_ptr(text) };
    if let Ok(text) = text.to_str() {
        state.update(text, caret);
    }
}

#[no_mangle]
extern "C" fn mikra_key(state: *mut App, code: u32, mods: u32) -> c_int {
    let state = unsafe { &mut *state };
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
        3 => state.submit(),
        4 => unsafe { ui_hide() },
        5 => unsafe { ui_quit() },
        6 => state.toggle_monitor(),
        7 => match open_settings() {
            Ok(()) => unsafe { ui_hide() },
            Err(error) => state.notice(&error),
        },
        _ => unreachable!(),
    }
    1
}

#[no_mangle]
extern "C" fn mikra_tick(state: *mut App) {
    unsafe { &mut *state }.poll();
}

const USAGE: &str = if cfg!(target_os = "linux") {
    "Usage: mikra [check | toggle | updates [open|later|skip] | languages | voices | settings] [-i] [-h] [-V] [--check-deps]"
} else {
    "Usage: mikra [check | updates [open|later|skip] | languages | voices | settings] [-i] [-h] [-V] [--check-deps]"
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
        "check" if rest.is_empty() => run_check(),
        "toggle" if cfg!(target_os = "linux") && rest.is_empty() => run_app(false),
        "--background" if cfg!(target_os = "linux") && rest.is_empty() => run_app(true),
        "updates" if rest.len() <= 1 => {
            updates::command(&Paths::resolve()?.config, rest.first().map(String::as_str))
        }
        "languages" => languages::command(&Paths::resolve()?, &rest),
        "voices" => voices::command(&rest),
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
    let speech = Speech::new(&config);
    let updates = updates::Checker::new(paths.config.clone(), config.update_interval_hours);
    let mut app = App {
        paths,
        config_mtime,
        config_tick: 0,
        updates,
        config,
        dictionary,
        speech,
        text: String::new(),
        caret: 0,
        revision: 0,
        suggestions: Vec::new(),
        selected: 0,
        playing: None,
        monitor: Monitor::new(),
        monitor_status: Status::Off,
        notice: String::new(),
    };
    let code = unsafe {
        ui_run(
            std::ptr::from_mut(&mut app).cast(),
            app.config.width,
            app.config.suggestions as u32,
            app.config.hotkey.code,
            app.config.hotkey.mods,
            c_int::from(background),
        )
    };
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

fn run_check() -> Result<(), String> {
    let paths = Paths::resolve()?;
    #[cfg(target_os = "linux")]
    if let Some(conf_path) = upgrade_legacy_pipewire_conf(&paths) {
        println!(
            "Updated {} — restart PipeWire with: systemctl --user restart pipewire pipewire-pulse wireplumber",
            conf_path.display()
        );
    }
    let config = Config::load(&paths)?;
    let speech = Speech::new(&config);
    println!("Configuration: {}", paths.config.display());
    println!("Data directory: {}", paths.data.display());
    speech.check()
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
    println!("Commands: check · updates · languages · voices · settings");
    println!("Flags:    -i/--info · -h/--help · -V/--version · --check-deps");
    Ok(())
}

fn help() {
    println!("{USAGE}");
    println!();
    println!("Commands:");
    println!("  (no args)                        Run Mikra and show the panel");
    println!("  check                            Validate paths, voices and the audio target");
    #[cfg(target_os = "linux")]
    println!("  toggle                           Show or hide the panel");
    println!("  updates [open|later|skip]       Check or manage release updates");
    println!("  languages [install|remove CODE]  Manage extra language packs (de, es, fr, he)");
    println!("  voices [list|install NAME...]    List or install speech voices");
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
