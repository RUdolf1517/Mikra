use super::*;
use crate::{mikra_change, mikra_key, mikra_ready, mikra_tick};
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    origin: Point,
    w: f64,
    h: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Range {
    location: usize,
    length: usize,
}
#[repr(C)]
#[derive(Default)]
struct Pair(u32, u32);
extern "C" {
    fn GetApplicationEventTarget() -> Id;
    fn RegisterEventHotKey(
        key: u32,
        mods: u32,
        id: Pair,
        target: Id,
        options: u32,
        out: *mut Id,
    ) -> i32;
    fn UnregisterEventHotKey(key: Id) -> i32;
    fn InstallEventHandler(
        target: Id,
        callback: unsafe extern "C" fn(Id, Id, Id) -> i32,
        count: u32,
        events: *const Pair,
        data: Id,
        handler: *mut Id,
    ) -> i32;
    fn RemoveEventHandler(handler: Id) -> i32;
    fn GetEventParameter(
        event: Id,
        name: u32,
        kind: u32,
        actual: Id,
        size: u32,
        length: Id,
        result: *mut Pair,
    ) -> i32;
}
// Carbon virtual keys identify physical positions independently of the input language.
const KEYS: &[(u32, u16)] = &[
    (97, 0),
    (98, 11),
    (99, 8),
    (100, 2),
    (101, 14),
    (102, 3),
    (103, 5),
    (104, 4),
    (105, 34),
    (106, 38),
    (107, 40),
    (108, 37),
    (109, 46),
    (110, 45),
    (111, 31),
    (112, 35),
    (113, 12),
    (114, 15),
    (115, 1),
    (116, 17),
    (117, 32),
    (118, 9),
    (119, 13),
    (120, 7),
    (121, 16),
    (122, 6),
    (48, 29),
    (49, 18),
    (50, 19),
    (51, 20),
    (52, 21),
    (53, 23),
    (54, 22),
    (55, 26),
    (56, 28),
    (57, 25),
    (32, 49),
    (44, 43),
    (46, 47),
    (47, 44),
    (45, 27),
    (61, 24),
    (59, 41),
    (91, 33),
    (93, 30),
    (92, 42),
    (39, 39),
    (96, 50),
    (0xff52, 126),
    (0xff54, 125),
    (0xff51, 123),
    (0xff53, 124),
    (0xff09, 48),
    (0xff0d, 36),
    (0xff1b, 53),
    (0xff08, 51),
    (0xffff, 117),
    (0xff50, 115),
    (0xff57, 119),
    (0xff55, 116),
    (0xff56, 121),
    (0xffbe, 122),
    (0xffbf, 120),
    (0xffc0, 99),
    (0xffc1, 118),
    (0xffc2, 96),
    (0xffc3, 97),
    (0xffc4, 98),
    (0xffc5, 100),
    (0xffc6, 101),
    (0xffc7, 109),
    (0xffc8, 103),
    (0xffc9, 111),
];
struct Panel {
    app: Id,
    state: Id,
    window: Id,
    entry: Id,
    labels: Vec<Id>,
    hint: Id,
    status: Id,
    changing: Cell<bool>,
    hotkey: Cell<Id>,
    width: f64,
}
thread_local! {static ACTIVE:Cell<*const Panel>=const{Cell::new(ptr::null())};}
fn panel<T>(f: impl FnOnce(&Panel) -> T) -> T {
    let ptr = ACTIVE.get();
    assert!(!ptr.is_null());
    unsafe { f(&*ptr) }
}
unsafe fn screen() -> Rect {
    let mouse = msg!(class(c"NSEvent"), c"mouseLocation", Point);
    let screens = msg!(class(c"NSScreen"), c"screens", Id);
    for i in 0..msg!(screens, c"count", usize) {
        let s = msg!(screens,c"objectAtIndex:",Id,usize=>i);
        let frame = msg!(s, c"frame", Rect);
        if (frame.origin.x..frame.origin.x + frame.w).contains(&mouse.x)
            && (frame.origin.y..frame.origin.y + frame.h).contains(&mouse.y)
        {
            return msg!(s, c"visibleFrame", Rect);
        }
    }
    let s = msg!(class(c"NSScreen"), c"mainScreen", Id);
    msg!(s, c"visibleFrame", Rect)
}
impl Panel {
    unsafe fn visible(&self) -> bool {
        msg!(self.window, c"isVisible", bool)
    }
    unsafe fn sync(&self) {
        if self.changing.get() || !self.visible() {
            return;
        }
        let editor = msg!(self.entry, c"currentEditor", Id);
        if editor.is_null() || msg!(editor, c"hasMarkedText", bool) {
            return;
        }
        let value = msg!(editor, c"string", Id);
        let range = msg!(editor, c"selectedRange", Range);
        let pos = range.location.min(msg!(value, c"length", usize));
        let prefix = msg!(value,c"substringToIndex:",Id,usize=>pos);
        let utf8 = msg!(value, c"UTF8String", Str);
        if !utf8.is_null()
            && CStr::from_ptr(utf8).to_bytes().len()
                == msg!(value,c"lengthOfBytesUsingEncoding:",usize,usize=>4)
        {
            mikra_change(
                self.state,
                utf8,
                msg!(prefix,c"lengthOfBytesUsingEncoding:",usize,usize=>4),
            )
        }
    }
    unsafe fn layout(&self) {
        let old = self.changing.replace(true);
        let mut frame = msg!(self.window, c"frame", Rect);
        let mut y = 14.;
        for view in [self.status, self.hint]
            .into_iter()
            .chain(self.labels.iter().rev().copied())
            .chain([self.entry])
        {
            if msg!(view, c"isHidden", bool) {
                continue;
            }
            let w = self.width - 32.;
            let h = if view == self.entry {
                32.
            } else if view == self.status || view == self.hint {
                let cell = msg!(view, c"cell", Id);
                let size = msg!(cell,c"cellSizeForBounds:",Point,Rect=>Rect{origin:Point::default(),w,h:1000.});
                size.y.ceil().clamp(16., 160.)
            } else {
                21.
            };
            msg!(view,c"setFrame:",(),Rect=>Rect{origin:Point{x:16.,y},w,h});
            y += h + 5.;
        }
        let height = y + 9.;
        frame.origin.y += (frame.h - height) / 2.;
        frame.h = height;
        msg!(self.window,c"setFrame:display:",(),Rect=>frame,bool=>self.visible());
        self.changing.set(old)
    }
}
pub unsafe fn ui_rows(items: *const Str, count: usize, selected: usize) {
    panel(|p| {
        for (i, &label) in p.labels.iter().enumerate() {
            msg!(label,c"setHidden:",(),bool=>i>=count);
            if i < count {
                let text = CStr::from_ptr(*items.add(i)).to_string_lossy();
                let line = ns(&format!(
                    "\u{2066}{}  \u{2068}{text}\u{2069}\u{2069}",
                    if i == selected { "›" } else { " " }
                ));
                msg!(label,c"setStringValue:",(),Id=>line);
                let color = if i == selected {
                    msg!(class(c"NSColor"), c"controlAccentColor", Id)
                } else {
                    msg!(class(c"NSColor"), c"labelColor", Id)
                };
                msg!(label,c"setTextColor:",(),Id=>color);
            }
        }
        p.layout()
    })
}
pub unsafe fn ui_hint(text: Str) {
    panel(|p| {
        msg!(p.hint,c"setStringValue:",(),Id=>string(text));
        p.layout()
    })
}
pub unsafe fn ui_status(text: Str) {
    panel(|p| {
        msg!(p.status,c"setStringValue:",(),Id=>string(text));
        msg!(p.status,c"setHidden:",(),bool=>*text==0);
        p.layout()
    })
}
pub unsafe fn ui_set_text(text: Str, caret: usize) {
    panel(|p| {
        p.changing.set(true);
        let editor = msg!(p.entry, c"currentEditor", Id);
        if editor.is_null() {
            msg!(p.entry,c"setStringValue:",(),Id=>string(text))
        } else {
            msg!(editor,c"setString:",(),Id=>string(text));
            let location = CStr::from_ptr(text)
                .to_string_lossy()
                .get(..caret)
                .unwrap_or("")
                .encode_utf16()
                .count();
            msg!(editor,c"setSelectedRange:",(),Range=>Range{location,length:0});
        }
        p.changing.set(false);
    })
}
pub unsafe fn ui_show() {
    panel(|p| {
        if p.visible() && msg!(p.window, c"isKeyWindow", bool) {
            return;
        }
        p.changing.set(true);
        let screen = screen();
        let frame = msg!(p.window, c"frame", Rect);
        let origin = Point {
            x: screen.origin.x + (screen.w - frame.w) / 2.,
            y: screen.origin.y + (screen.h - frame.h) / 2.,
        };
        msg!(p.window,c"setFrameOrigin:",(),Point=>origin);
        msg!(p.window,c"makeKeyAndOrderFront:",(),Id=>NIL);
        msg!(p.window,c"makeFirstResponder:",bool,Id=>p.entry);
        let editor = msg!(p.entry, c"currentEditor", Id);
        let text = msg!(editor, c"string", Id);
        let location = msg!(text, c"length", usize);
        msg!(editor,c"setSelectedRange:",(),Range=>Range{location,length:0});
        p.changing.set(false)
    })
}
pub unsafe fn ui_hide() {
    panel(|p| {
        p.changing.set(true);
        msg!(p.window,c"orderOut:",(),Id=>NIL);
        p.changing.set(false)
    })
}
pub unsafe fn ui_quit() {
    ui_hide();
    panel(|p| msg!(p.app,c"stop:",(),Id=>NIL))
}
const SIGNATURE: u32 = u32::from_be_bytes(*b"Mikr");
pub unsafe fn ui_hotkey(key: u32, mods: u32) -> i32 {
    let Some(&(_, physical)) = KEYS.iter().find(|&&(k, _)| k == key) else {
        return 0;
    };
    let flags = ((mods & 1) << 9) | ((mods & 2) << 11) | ((mods & 4) << 9) | ((mods & 8) << 5);
    let mut next = NIL;
    if RegisterEventHotKey(
        physical.into(),
        flags,
        Pair(SIGNATURE, 1),
        GetApplicationEventTarget(),
        0,
        &mut next,
    ) != 0
    {
        return 0;
    }
    let old = panel(|p| p.hotkey.replace(next));
    if !old.is_null() {
        UnregisterEventHotKey(old);
    }
    1
}
unsafe extern "C" fn hotkey(_: Id, event: Id, _: Id) -> i32 {
    let mut id = Pair::default();
    if GetEventParameter(
        event,
        u32::from_be_bytes(*b"----"),
        u32::from_be_bytes(*b"hkid"),
        NIL,
        8,
        NIL,
        &mut id,
    ) != 0
        || id.0 != SIGNATURE
        || id.1 != 1
    {
        return -9874;
    }
    panel(|p| {
        if p.visible() && msg!(p.window, c"isKeyWindow", bool) {
            p.sync();
            ui_hide()
        } else {
            ui_show()
        }
    });
    0
}
unsafe extern "C" fn key_window(_: Id, _: Id) -> bool {
    true
}
unsafe extern "C" fn main_window(_: Id, _: Id) -> bool {
    false
}
unsafe extern "C" fn tick(_: Id, _: Id, _: Id) {
    panel(|p| {
        p.sync();
        mikra_tick(p.state, p.visible().into())
    })
}
unsafe extern "C" fn event(window: Id, selector: Id, ev: Id) {
    let parent = class_getMethodImplementation(class(c"NSPanel"), selector);
    let forward: unsafe extern "C" fn(Id, Id, Id) = std::mem::transmute(parent);
    if ACTIVE.get().is_null() {
        forward(window, selector, ev);
        return;
    }
    let handled = panel(|p| {
        if p.changing.get() || msg!(ev, c"type", usize) != 10 || !msg!(window, c"isKeyWindow", bool)
        {
            return false;
        }
        let editor = msg!(p.entry, c"currentEditor", Id);
        if msg!(editor, c"hasMarkedText", bool) {
            return false;
        }
        p.sync();
        let code = msg!(ev, c"keyCode", u16);
        let code = if code == 76 { 36 } else { code };
        let Some(&(key, _)) = KEYS.iter().find(|&&(_, k)| k == code) else {
            return false;
        };
        let flags = msg!(ev, c"modifierFlags", usize);
        mikra_key(p.state, key, ((flags >> 17) & 15) as u32) != 0
    });
    if !handled {
        forward(window, selector, ev);
        panel(|p| p.sync())
    }
}
unsafe fn panel_class() -> Id {
    let name = c"MikraPanel";
    let cls = objc_allocateClassPair(class(c"NSPanel"), name.as_ptr(), 0);
    if cls.is_null() {
        return class(name);
    }
    for (selector, imp, types) in [
        (c"canBecomeKeyWindow", key_window as *const c_void, c"B@:"),
        (c"canBecomeMainWindow", main_window as _, c"B@:"),
        (c"sendEvent:", event as _, c"v@:@"),
        (c"mikraTick:", tick as _, c"v@:@"),
    ] {
        class_addMethod(
            cls,
            sel_registerName(selector.as_ptr()),
            imp,
            types.as_ptr(),
        );
    }
    objc_registerClassPair(cls);
    cls
}
pub unsafe fn ui_run(
    state: Id,
    width: u32,
    rows: u32,
    key: u32,
    mods: u32,
    _background: i32,
) -> i32 {
    let _pool = Pool::new();
    let app = msg!(class(c"NSApplication"), c"sharedApplication", Id);
    msg!(app,c"setActivationPolicy:",bool,isize=>1);
    let width = f64::from(width).min((screen().w - 32.).max(280.));
    let alloc = msg!(panel_class(), c"alloc", Id);
    let window = msg!(alloc,c"initWithContentRect:styleMask:backing:defer:",Id,Rect=>Rect{origin:Point::default(),w:width,h:80.},usize=>128,usize=>2,bool=>false);
    if window.is_null() {
        return 1;
    }
    let _window = Owned(window);
    msg!(window,c"setReleasedWhenClosed:",(),bool=>false);
    msg!(window,c"setTitle:",(),Id=>ns("Mikra"));
    msg!(window,c"setLevel:",(),isize=>3);
    msg!(window,c"setHidesOnDeactivate:",(),bool=>false);
    msg!(window,c"setOpaque:",(),bool=>false);
    msg!(window,c"setBackgroundColor:",(),Id=>msg!(class(c"NSColor"),c"clearColor",Id));
    msg!(window,c"setHasShadow:",(),bool=>true);
    msg!(window,c"setCollectionBehavior:",(),usize=>258);
    let effect = Owned(msg!(class(c"NSVisualEffectView"), c"new", Id));
    msg!(effect.0,c"setMaterial:",(),isize=>13);
    msg!(effect.0,c"setWantsLayer:",(),bool=>true);
    let layer = msg!(effect.0, c"layer", Id);
    msg!(layer,c"setCornerRadius:",(),f64=>16.);
    msg!(layer,c"setMasksToBounds:",(),bool=>true);
    msg!(window,c"setContentView:",(),Id=>effect.0);
    let add = |view: Id, size: f64| {
        let font = msg!(class(c"NSFont"),c"systemFontOfSize:",Id,f64=>size);
        msg!(view,c"setFont:",(),Id=>font);
        msg!(effect.0,c"addSubview:",(),Id=>view);
        view
    };
    let field = class(c"NSTextField");
    let empty = ns("");
    let entry = add(msg!(field,c"textFieldWithString:",Id,Id=>empty), 19.);
    msg!(entry,c"setPlaceholderString:",(),Id=>ns("Type text to speak"));
    msg!(entry,c"setUsesSingleLineMode:",(),bool=>true);
    msg!(msg!(entry,c"cell",Id),c"setScrollable:",(),bool=>true);
    let labels = (0..rows)
        .map(|_| {
            let label = add(msg!(field,c"labelWithString:",Id,Id=>empty), 15.);
            msg!(label,c"setLineBreakMode:",(),usize=>4);
            msg!(label,c"setHidden:",(),bool=>true);
            label
        })
        .collect();
    let hint = add(msg!(field,c"wrappingLabelWithString:",Id,Id=>empty), 12.);
    let status = add(msg!(field,c"wrappingLabelWithString:",Id,Id=>empty), 13.);
    for label in [hint, status] {
        msg!(label,c"setTextColor:",(),Id=>msg!(class(c"NSColor"),c"secondaryLabelColor",Id));
    }
    msg!(status,c"setHidden:",(),bool=>true);
    let p = Panel {
        app,
        state,
        window,
        entry,
        labels,
        hint,
        status,
        changing: Cell::new(false),
        hotkey: Cell::new(NIL),
        width,
    };
    ACTIVE.set(&p);
    let mut handler = NIL;
    let event_type = Pair(u32::from_be_bytes(*b"keyb"), 6);
    let result = if InstallEventHandler(
        GetApplicationEventTarget(),
        hotkey,
        1,
        &event_type,
        NIL,
        &mut handler,
    ) != 0
        || ui_hotkey(key, mods) == 0
    {
        eprintln!("Mikra: could not register the global shortcut. Check hotkey in config.conf.");
        1
    } else {
        let timer = msg!(class(c"NSTimer"),c"scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:",Id,f64=>0.06,Id=>window,Id=>sel_registerName(c"mikraTick:".as_ptr()),Id=>NIL,bool=>true);
        mikra_ready(state);
        msg!(app, c"run", ());
        msg!(timer, c"invalidate", ());
        UnregisterEventHotKey(p.hotkey.get());
        0
    };
    if !handler.is_null() {
        RemoveEventHandler(handler);
    }
    ACTIVE.set(ptr::null());
    result
}
