mod config;
mod speech;
mod suggest;

use config::{Config, Key, Paths};
use speech::{Job, Speech};
use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    process::ExitCode,
    sync::mpsc::TryRecvError,
};
use suggest::{Dictionary, Suggestion};

extern "C" {
    fn ui_run(state: *mut c_void, width: u32, rows: u32, hotkey: u32, modifiers: u32) -> c_int;
    fn ui_rows(items: *const *const c_char, count: usize, selected: usize);
    fn ui_status(text: *const c_char);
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
    config: Config,
    dictionary: Dictionary,
    speech: Speech,
    text: String,
    caret: usize,
    revision: u64,
    suggestions: Vec<Suggestion>,
    selected: usize,
    playing: Option<Playing>,
}

fn status(message: &str) {
    if let Ok(value) = CString::new(message) {
        unsafe { ui_status(value.as_ptr()) };
    }
}

impl App {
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
        self.suggestions = self
            .dictionary
            .suggest(&self.text, self.caret, self.config.suggestions);
        self.render();
    }

    fn render(&self) {
        let values: Vec<_> = self
            .suggestions
            .iter()
            .map(|suggestion| CString::new(suggestion.text.as_str()).unwrap())
            .collect();
        let pointers: Vec<_> = values.iter().map(|value| value.as_ptr()).collect();
        unsafe { ui_rows(pointers.as_ptr(), pointers.len(), self.selected) };
    }

    fn set_field(&self) {
        let text = CString::new(self.text.as_str()).unwrap();
        unsafe { ui_set_text(text.as_ptr(), self.caret) };
    }

    fn accept(&mut self) {
        let Some(suggestion) = self.suggestions.get(self.selected) else {
            return;
        };
        if self.text.len() - suggestion.range.len() + suggestion.text.len() > MAX_BYTES {
            status("The suggestion would make the text too long.");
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
            status("Text is too long. Enter up to 16 KiB of UTF-8 text.");
            return;
        }
        let previous = self.playing.take().map(|playing| playing.job);
        match self.speech.submit(text.into(), previous) {
            Ok(job) => {
                self.playing = Some(Playing {
                    job,
                    revision: self.revision,
                });
                status("Speaking…");
                unsafe { ui_hide() };
            }
            Err(error) => status(&error),
        }
    }

    fn poll(&mut self) {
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
                status("");
                if version == self.revision {
                    self.text.clear();
                    self.caret = 0;
                    self.selected = 0;
                    self.set_field();
                    self.refresh();
                }
            }
            Err(error) => {
                status(&error);
                unsafe { ui_show() };
            }
        }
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
        config,
        dictionary,
        speech,
        text: String::new(),
        caret: 0,
        revision: 0,
        suggestions: Vec::new(),
        selected: 0,
        playing: None,
    };
    let code = unsafe {
        ui_run(
            std::ptr::from_mut(&mut app).cast(),
            app.config.width,
            app.config.suggestions as u32,
            app.config.hotkey.code,
            app.config.hotkey.mods,
        )
    };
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
