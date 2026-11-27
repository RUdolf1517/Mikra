mod config;
mod monitor;
mod settings;
mod speech;
mod suggest;

use config::{Config, Key, Paths, CTRL, MAX_SUGGESTIONS};
use monitor::{Monitor, Status};
use settings::{Prepared, Settings};
use speech::{Job, Speech};
use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    process::ExitCode,
    sync::mpsc::{self, TryRecvError},
    thread,
};
use suggest::{Dictionary, Suggestion};

extern "C" {
    fn ui_run(state: *mut c_void, width: u32, rows: u32, hotkey: u32, modifiers: u32) -> c_int;
    fn ui_rows(items: *const *const c_char, count: usize, selected: usize);
    fn ui_status(text: *const c_char);
    fn ui_caption(placeholder: *const c_char, hint: *const c_char);
    fn ui_select_text();
    fn ui_width(width: u32);
    fn ui_reserve_hotkey(key: u32, modifiers: u32) -> c_int;
    fn ui_finish_hotkey(commit: c_int);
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
    config: Config,
    dictionary: Dictionary,
    speech: Speech,
    text: String,
    caret: usize,
    revision: u64,
    suggestions: Vec<Suggestion>,
    selected: usize,
    playing: Option<Playing>,
    settings: Option<Settings>,
    saving: Option<mpsc::Receiver<Result<Prepared, String>>>,
    monitor: Monitor,
    monitor_status: Status,
    notice: String,
}

fn draw_rows<'a>(items: impl Iterator<Item = &'a str>, selected: usize) {
    let values: Vec<_> = items
        .map(|value| CString::new(value).expect("validated label"))
        .collect();
    let pointers: Vec<_> = values.iter().map(|value| value.as_ptr()).collect();
    unsafe { ui_rows(pointers.as_ptr(), pointers.len(), selected) };
}

impl App {
    fn update(&mut self, text: &str, caret: usize) {
        if let Some(settings) = &mut self.settings {
            if settings.edit(text) {
                self.saving = None;
                self.notice("");
                self.render();
            }
            return;
        }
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
    }

    fn render(&self) {
        if let Some(settings) = &self.settings {
            let (rows, selected) = settings.rows();
            draw_rows(rows.iter().map(String::as_str), selected);
        } else {
            draw_rows(
                self.suggestions.iter().map(|row| row.text.as_str()),
                self.selected,
            );
        }
    }

    fn notice(&mut self, message: &str) {
        self.notice = message.to_owned();
        self.render_status();
    }

    fn render_status(&self) {
        let audio = self.monitor_status.message();
        let combined = [self.notice.as_str(), audio]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(
                "
",
            );
        if let Ok(text) = CString::new(combined) {
            unsafe { ui_status(text.as_ptr()) };
        }
    }

    fn caption(&self) {
        let (placeholder, hint) = if let Some(settings) = &self.settings {
            let title = format!("Edit {}", settings.key().replace('_', " "));
            let platform = if cfg!(target_os = "linux") {
                "
Set the global shortcut in Plasma."
            } else {
                ""
            };
            (
                title,
                format!(
                    "Settings · ↑/↓ move · Ctrl+S save · Ctrl+R reset field · Esc cancel{platform}"
                ),
            )
        } else {
            (
                "Type text to speak".into(),
                format!(
                    "{} settings · {} listen to virtual mic",
                    self.config.keys[6], self.config.keys[7],
                ),
            )
        };
        let placeholder = CString::new(placeholder).unwrap();
        let hint = CString::new(hint).unwrap();
        unsafe { ui_caption(placeholder.as_ptr(), hint.as_ptr()) };
    }

    fn set_field(&self) {
        let (value, caret) = if let Some(settings) = &self.settings {
            (settings.value(), settings.value().len())
        } else {
            (self.text.as_str(), self.caret)
        };
        let text = CString::new(value).expect("validated text");
        unsafe { ui_set_text(text.as_ptr(), caret) };
    }

    fn show_setting(&self) {
        self.caption();
        self.set_field();
        unsafe { ui_select_text() };
        self.render();
    }

    fn open_settings(&mut self) {
        match Settings::open(&self.paths) {
            Ok(settings) => {
                self.settings = Some(settings);
                self.notice("");
                self.show_setting();
            }
            Err(error) => self.notice(&error),
        }
    }

    fn close_settings(&mut self, notice: &str) {
        self.saving = None;
        self.settings = None;
        self.caption();
        self.set_field();
        self.refresh();
        self.notice(notice);
    }

    fn save_settings(&mut self) {
        if self.saving.is_some() {
            return;
        }
        let contents = match self.settings.as_ref().unwrap().candidate() {
            Ok(contents) => contents,
            Err(error) => {
                self.notice(&error);
                return;
            }
        };
        let paths = self.paths.clone();
        let (send, result) = mpsc::channel();
        match thread::Builder::new()
            .name("mikra-settings".into())
            .spawn(move || {
                let _ = send.send(Prepared::load(&paths, contents));
            }) {
            Ok(_) => {
                self.saving = Some(result);
                self.notice("Checking settings…");
            }
            Err(error) => self.notice(&error.to_string()),
        }
    }

    fn poll_settings(&mut self) {
        let Some(saving) = &self.saving else { return };
        let result = match saving.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The settings check did not complete.".into()),
            Ok(result) => result,
        };
        self.saving = None;
        if let Err(error) = result.and_then(|prepared| self.apply_settings(prepared)) {
            self.notice(&error);
        }
    }

    fn apply_settings(&mut self, prepared: Prepared) -> Result<(), String> {
        let hotkey = prepared.config.hotkey;
        let hotkey_changed = hotkey != self.config.hotkey;
        if hotkey_changed {
            let error = unsafe { ui_reserve_hotkey(hotkey.code, hotkey.mods) };
            if error != 0 {
                return Err(format!(
                    "Global shortcut {hotkey} is unavailable. Choose another shortcut."
                ));
            }
        }
        let saved = self
            .settings
            .as_ref()
            .unwrap()
            .persist(&self.paths, &prepared.contents);
        if hotkey_changed {
            unsafe { ui_finish_hotkey(i32::from(saved.is_ok())) };
        }
        saved?;
        let reroute = self.monitor_status.active() && self.config.device != prepared.config.device;
        self.config = prepared.config;
        self.dictionary = prepared.dictionary;
        self.speech = prepared.speech;
        if reroute {
            self.monitor.stop();
            self.monitor_status = self.monitor.start(&self.config);
        }
        unsafe { ui_width(self.config.width) };
        self.selected = 0;
        self.close_settings("Settings saved");
        Ok(())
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
        if text.len() > MAX_BYTES {
            self.notice("Text is too long. Enter up to 16 KiB of UTF-8 text.");
            return;
        }
        let previous = self.playing.take().map(|playing| playing.job);
        match self.speech.submit(text.into(), previous) {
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
        self.poll_settings();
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
                    if self.settings.is_none() {
                        self.set_field();
                    }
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
    state.caption();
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
    if let Some(settings) = &mut state.settings {
        match (key.code, key.mods) {
            (0xff52 | 0xff54 | 0xff0d, 0) => {
                settings.step(key.code != 0xff52);
                state.show_setting();
            }
            (0xff1b, 0) => state.close_settings(""),
            (115, CTRL) => state.save_settings(),
            (114, CTRL) => {
                settings.reset();
                state.saving = None;
                state.notice("");
                state.show_setting();
            }
            _ => return 0,
        }
        return 1;
    }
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
        6 => state.open_settings(),
        7 => state.toggle_monitor(),
        _ => unreachable!(),
    }
    1
}

#[no_mangle]
extern "C" fn mikra_tick(state: *mut App) {
    unsafe { &mut *state }.poll();
}

fn run() -> Result<(), String> {
    let usage = if cfg!(target_os = "linux") {
        "Usage: mikra [toggle | check]"
    } else {
        "Usage: mikra [check]"
    };
    let mut args = std::env::args().skip(1);
    let mode = args.next();
    if args.next().is_some() {
        return Err(usage.into());
    }
    match mode.as_deref() {
        None | Some("check") => {}
        Some("toggle") if cfg!(target_os = "linux") => {}
        Some("--version" | "-V") => {
            println!("mikra {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--help" | "-h") => {
            println!("{usage}");
            return Ok(());
        }
        _ => return Err(usage.into()),
    }
    let paths = Paths::resolve()?;
    let config = Config::load(&paths)?;
    let dictionary = Dictionary::load(&config)?;
    let speech = Speech::new(&config);
    if mode.as_deref() == Some("check") {
        println!("Configuration: {}", paths.config.display());
        println!("Data directory: {}", paths.data.display());
        return speech.check();
    }
    let mut app = App {
        paths,
        config,
        dictionary,
        speech,
        text: String::new(),
        caret: 0,
        revision: 0,
        suggestions: Vec::new(),
        selected: 0,
        playing: None,
        settings: None,
        saving: None,
        monitor: Monitor::new(),
        monitor_status: Status::Off,
        notice: String::new(),
    };
    let code = unsafe {
        ui_run(
            std::ptr::from_mut(&mut app).cast(),
            app.config.width,
            MAX_SUGGESTIONS as u32,
            app.config.hotkey.code,
            app.config.hotkey.mods,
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

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Mikra: {error}");
            ExitCode::FAILURE
        }
    }
}
