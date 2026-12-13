//! GTK owns all widgets. Callbacks run on the same thread as g_application_run.
mod ffi;
mod shortcuts;
use crate::{mikra_change, mikra_key, mikra_ready, mikra_tick};
use ffi::*;
pub use shortcuts::ui_hotkey;
use std::{
    cell::Cell,
    ffi::{CStr, CString},
};

struct Panel {
    app: Ptr,
    state: Ptr,
    width: i32,
    rows: usize,
    window: Cell<Ptr>,
    entry: Cell<Ptr>,
    hint: Cell<Ptr>,
    status: Cell<Ptr>,
    labels: [Cell<Ptr>; crate::config::MAX_SUGGESTIONS],
    updating: Cell<bool>,
    hidden: bool,
    failed: Cell<bool>,
    timer: Cell<u32>,
    hotkey: Cell<(u32, u32)>,
    shortcuts: shortcuts::Shortcuts,
}
thread_local! { static ACTIVE:Cell<*const Panel>=const {Cell::new(std::ptr::null())}; }
// The pointer is installed for the duration of the blocking GTK event loop.
// A shared borrow and Cell fields allow synchronous signal re-entry.
fn panel<T>(f: impl FnOnce(&Panel) -> T) -> T {
    let ptr = ACTIVE.get();
    assert!(!ptr.is_null());
    unsafe { f(&*ptr) }
}
impl Panel {
    unsafe fn visible(&self) -> bool {
        !self.window.get().is_null() && gtk_widget_get_visible(self.window.get()) != 0
    }
    unsafe fn sync(&self) {
        if self.updating.get() || !self.visible() {
            return;
        }
        let text = gtk_editable_get_text(self.entry.get());
        if text.is_null() {
            return;
        }
        let Ok(s) = CStr::from_ptr(text).to_str() else {
            return;
        };
        let offset = gtk_editable_get_position(self.entry.get()).max(0) as usize;
        let pos = s.char_indices().nth(offset).map_or(s.len(), |(i, _)| i);
        mikra_change(self.state, text, pos);
    }
    unsafe fn toggle(&self) {
        if self.visible() {
            self.sync();
            ui_hide()
        } else {
            ui_show()
        }
    }
}
pub unsafe fn ui_rows(items: *const Str, count: usize, selected: usize) {
    panel(|p| {
        for (i, label) in p.labels.iter().take(p.rows).enumerate() {
            let label = label.get();
            if i < count {
                let active = selected == i;
                let value = CStr::from_ptr(*items.add(i)).to_string_lossy();
                let line = CString::new(format!(
                    "\u{2066}{}  \u{2068}{value}\u{2069}\u{2069}",
                    if active { "›" } else { " " }
                ))
                .unwrap();
                gtk_label_set_text(label, line.as_ptr());
                if active {
                    gtk_widget_add_css_class(label, c"selected".as_ptr())
                } else {
                    gtk_widget_remove_css_class(label, c"selected".as_ptr())
                }
            }
            gtk_widget_set_visible(label, (i < count).into());
        }
    })
}
pub unsafe fn ui_hint(text: Str) {
    panel(|p| gtk_label_set_text(p.hint.get(), text))
}
pub unsafe fn ui_status(text: Str) {
    panel(|p| {
        gtk_label_set_text(p.status.get(), text);
        gtk_widget_set_visible(p.status.get(), (*text != 0).into())
    })
}
pub unsafe fn ui_set_text(text: Str, caret: usize) {
    panel(|p| {
        p.updating.set(true);
        gtk_editable_set_text(p.entry.get(), text);
        let s = CStr::from_ptr(text).to_string_lossy();
        gtk_editable_set_position(
            p.entry.get(),
            s.get(..caret).map_or(-1, |s| s.chars().count() as i32),
        );
        p.updating.set(false)
    })
}
pub unsafe fn ui_show() {
    panel(|p| {
        if p.visible() {
            return;
        }
        p.updating.set(true);
        gtk_layer_set_keyboard_mode(p.window.get(), 1);
        gtk_window_present(p.window.get());
        gtk_widget_grab_focus(p.entry.get());
        gtk_editable_set_position(p.entry.get(), -1);
        p.updating.set(false);
    })
}
pub unsafe fn ui_hide() {
    panel(|p| {
        gtk_layer_set_keyboard_mode(p.window.get(), 0);
        gtk_widget_set_visible(p.window.get(), 0)
    })
}
pub unsafe fn ui_quit() {
    ui_hide();
    panel(|p| g_application_quit(p.app))
}
unsafe extern "C" fn changed(_: Ptr, _: Ptr) {
    panel(|p| p.sync())
}
unsafe extern "C" fn caret(_: Ptr, _: Ptr, _: Ptr) {
    panel(|p| p.sync())
}
unsafe extern "C" fn close(_: Ptr, _: Ptr) -> i32 {
    ui_hide();
    1
}
unsafe extern "C" fn tick(_: Ptr) -> i32 {
    panel(|p| mikra_tick(p.state, p.visible().into()));
    1
}
fn canonical(key: u32) -> u32 {
    match key {
        0xfe20 => 0xff09,
        0xff8d => 0xff0d,
        0xff96..=0xff99 => key - 0x45,
        _ => key,
    }
}
unsafe extern "C" fn pressed(_: Ptr, key: u32, code: u32, flags: u32, _: Ptr) -> i32 {
    let mods = (flags & 1)
        | ((flags & 4) >> 1)
        | ((flags & 8) >> 1)
        | (u32::from(flags & (1 << 26) != 0 || (flags & (1 << 28) != 0 && flags & 8 == 0)) << 3);
    panel(|p| {
        p.sync();
        let dispatch = |key| {
            if p.hotkey.get() == (key, mods) {
                ui_hide();
                true
            } else {
                mikra_key(p.state, key, mods) != 0
            }
        };
        if dispatch(canonical(gdk_keyval_to_lower(key))) {
            return 1;
        }
        if mods & 14 == 0 {
            return 0;
        }
        let mut keys = NIL;
        let mut values = std::ptr::null_mut();
        let mut n = 0;
        let display = gtk_widget_get_display(p.window.get());
        if gdk_display_map_keycode(display, code, &mut keys, &mut values, &mut n) == 0 {
            return 0;
        }
        let handled = (0..n).any(|i| {
            let v = gdk_keyval_to_lower(*values.add(i as usize));
            (33..=126).contains(&v) && dispatch(v)
        });
        g_free(keys);
        g_free(values.cast());
        handled.into()
    })
}
unsafe extern "C" fn activate(_: Ptr, _: Ptr) {
    panel(|p| {
        if !p.window.get().is_null() {
            p.toggle();
            return;
        }
        if gtk_layer_is_supported() == 0 {
            eprintln!("Mikra needs a Wayland compositor with Layer Shell support.");
            p.failed.set(true);
            g_application_quit(p.app);
            return;
        }
        let w = gtk_application_window_new(p.app);
        p.window.set(w);
        gtk_window_set_title(w, c"Mikra".as_ptr());
        gtk_window_set_decorated(w, 0);
        gtk_window_set_default_size(w, p.width, -1);
        gtk_layer_init_for_window(w);
        gtk_layer_set_namespace(w, c"mikra".as_ptr());
        gtk_layer_set_layer(w, 3);
        gtk_layer_set_exclusive_zone(w, -1);
        g_signal_connect_data(w, c"close-request".as_ptr(), close as _, NIL, NIL, 0);
        let css = gtk_css_provider_new();
        gtk_css_provider_load_from_string(css,c"window.mikra { background-color: @theme_base_color; border: 1px solid alpha(@theme_fg_color,.20); border-radius: 16px; } .mikra entry { font-size: 19px; padding: 8px; } .mikra .choice { padding: 4px 8px; font-size: 14px; } .mikra .choice.selected { border-radius: 6px; background-color: alpha(@theme_selected_bg_color,.24); font-weight: bold; }".as_ptr());
        gtk_style_context_add_provider_for_display(gtk_widget_get_display(w), css, 600);
        g_object_unref(css);
        gtk_widget_add_css_class(w, c"mikra".as_ptr());
        let list = gtk_box_new(1, 5);
        gtk_widget_set_margin_start(list, 16);
        gtk_widget_set_margin_end(list, 16);
        gtk_widget_set_margin_top(list, 16);
        gtk_widget_set_margin_bottom(list, 16);
        gtk_window_set_child(w, list);
        let entry = gtk_entry_new();
        p.entry.set(entry);
        gtk_entry_set_placeholder_text(entry, c"Type text to speak".as_ptr());
        gtk_box_append(list, entry);
        gtk_window_set_focus(w, entry);
        g_signal_connect_data(entry, c"changed".as_ptr(), changed as _, NIL, NIL, 0);
        g_signal_connect_data(
            entry,
            c"notify::cursor-position".as_ptr(),
            caret as _,
            NIL,
            NIL,
            0,
        );
        for slot in p.labels.iter().take(p.rows) {
            let label = gtk_label_new(NONE);
            slot.set(label);
            gtk_label_set_xalign(label, 0.0);
            gtk_label_set_ellipsize(label, 3);
            gtk_widget_add_css_class(label, c"choice".as_ptr());
            gtk_box_append(list, label);
            gtk_widget_set_visible(label, 0);
        }
        for slot in [&p.hint, &p.status] {
            let label = gtk_label_new(NONE);
            slot.set(label);
            gtk_label_set_xalign(label, 0.0);
            gtk_label_set_wrap(label, 1);
            gtk_widget_add_css_class(label, c"dim-label".as_ptr());
            gtk_box_append(list, label);
        }
        gtk_widget_set_visible(p.status.get(), 0);
        let keys = gtk_event_controller_key_new();
        gtk_event_controller_set_propagation_phase(keys, 1);
        g_signal_connect_data(keys, c"key-pressed".as_ptr(), pressed as _, NIL, NIL, 0);
        gtk_widget_add_controller(w, keys);
        g_application_hold(p.app);
        p.timer.set(g_timeout_add(60, tick, NIL));
        mikra_ready(p.state);
        if !p.hidden {
            ui_show()
        }
    })
}
pub unsafe fn ui_run(
    state: Ptr,
    width: u32,
    rows: u32,
    key: u32,
    mods: u32,
    background: i32,
) -> i32 {
    g_set_prgname(c"mikra".as_ptr());
    let app = gtk_application_new(c"io.github.rudolf1517.Mikra".as_ptr(), 0);
    let p = Panel {
        app,
        state,
        width: width as i32,
        rows: rows as usize,
        hidden: background != 0,
        hotkey: Cell::new((key, mods)),
        window: Cell::new(NIL),
        entry: Cell::new(NIL),
        hint: Cell::new(NIL),
        status: Cell::new(NIL),
        labels: std::array::from_fn(|_| Cell::new(NIL)),
        updating: Cell::new(false),
        failed: Cell::new(false),
        timer: Cell::new(0),
        shortcuts: shortcuts::Shortcuts::new(),
    };
    ACTIVE.set(&p);
    g_signal_connect_data(app, c"activate".as_ptr(), activate as _, NIL, NIL, 0);
    let status = g_application_run(app, 0, NIL);
    if p.timer.get() != 0 {
        g_source_remove(p.timer.get());
    }
    p.shortcuts.cleanup();
    g_object_unref(app);
    ACTIVE.set(std::ptr::null());
    if p.failed.get() {
        1
    } else {
        status
    }
}
