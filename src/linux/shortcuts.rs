//! KGlobalAccel first, then the desktop GlobalShortcuts portal.
use super::{ffi::*, panel, CStr, CString, Cell};
use std::cell::RefCell;
const KDE: Str = c"org.kde.kglobalaccel".as_ptr();
const ROOT: Str = c"/kglobalaccel".as_ptr();
const ACCEL: Str = c"org.kde.KGlobalAccel".as_ptr();
const PORTAL: Str = c"org.freedesktop.portal.Desktop".as_ptr();
const DESKTOP: Str = c"/org/freedesktop/portal/desktop".as_ptr();
const GLOBAL: Str = c"org.freedesktop.portal.GlobalShortcuts".as_ptr();
const ACTION: &str = "['mikra','toggle','Mikra','Show or hide Mikra']";

fn qt_key(key: u32, mods: u32) -> Option<u32> {
    let code = match key {
        97..=122 => key - 32,
        32..=126 => key,
        0xffbe..=0xffc9 => 0x01000030 + key - 0xffbe,
        0xff1b => 0x01000000,
        0xff09 => 0x01000001,
        0xff08 => 0x01000003,
        0xff0d => 0x01000004,
        0xffff => 0x01000007,
        0xff50 => 0x01000010,
        0xff57 => 0x01000011,
        0xff51..=0xff56 => 0x01000012 + key - 0xff51,
        _ => return None,
    };
    Some(code | ((mods & 15) << 25))
}
// g_variant_parse and child accessors return full references. D-Bus calls
// borrow non-floating arguments for the duration of a call.
struct Variant(Ptr);
impl Drop for Variant {
    fn drop(&mut self) {
        unsafe { g_variant_unref(self.0) }
    }
}
impl Variant {
    fn new(ptr: Ptr) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }
    fn parse(value: &str) -> Option<Self> {
        let value = CString::new(value).ok()?;
        unsafe { Self::new(g_variant_parse(NIL, value.as_ptr(), NONE, NIL, NIL)) }
    }
    unsafe fn string(&self) -> Option<&CStr> {
        if g_variant_is_of_type(self.0, c"s".as_ptr()) == 0
            && g_variant_is_of_type(self.0, c"o".as_ptr()) == 0
        {
            return None;
        }
        Some(CStr::from_ptr(g_variant_get_string(self.0, NIL)))
    }
}
unsafe fn child(parent: Ptr, index: usize) -> Option<Variant> {
    if g_variant_n_children(parent) <= index {
        return None;
    }
    Variant::new(g_variant_get_child_value(parent, index))
}
pub(super) struct Shortcuts {
    bus: Cell<Ptr>,
    subscriptions: RefCell<Vec<u32>>,
    kde: Cell<bool>,
    modern: Cell<bool>,
    portal: Cell<bool>,
    session: RefCell<Option<String>>,
    trigger: RefCell<String>,
    id: RefCell<String>,
}
impl Shortcuts {
    pub(super) fn new() -> Self {
        Self {
            bus: Cell::new(NIL),
            subscriptions: RefCell::default(),
            kde: Cell::new(false),
            modern: Cell::new(false),
            portal: Cell::new(false),
            session: RefCell::default(),
            trigger: RefCell::default(),
            id: RefCell::default(),
        }
    }
    unsafe fn call(
        &self,
        service: Str,
        path: Str,
        interface: Str,
        method: &CStr,
        params: &str,
    ) -> Option<Variant> {
        let args = Variant::parse(params)?;
        Variant::new(g_dbus_connection_call_sync(
            self.bus.get(),
            service,
            path,
            interface,
            method.as_ptr(),
            args.0,
            NIL,
            0,
            1500,
            NIL,
            NIL,
        ))
    }
    unsafe fn subscribe(
        &self,
        service: Str,
        path: Str,
        interface: Str,
        member: &CStr,
        handler: Signal,
    ) {
        let token = g_dbus_connection_signal_subscribe(
            self.bus.get(),
            service,
            interface,
            member.as_ptr(),
            path,
            NONE,
            0,
            handler,
            NIL,
            NIL,
        );
        self.subscriptions.borrow_mut().push(token);
    }
    unsafe fn register_kde(&self, key: u32) -> Option<i32> {
        self.call(KDE, ROOT, ACCEL, c"doRegister", &format!("({ACTION},)"))?;
        let set = |flag| {
            self.call(
                KDE,
                ROOT,
                ACCEL,
                c"setShortcutKeys",
                &format!("({ACTION},[([{key}],)],uint32 {flag})"),
            )
        };
        set(8);
        let result = set(6)?;
        let active = child(result.0, 0)?;
        if !self.kde.get() {
            let component = self.call(KDE, ROOT, ACCEL, c"getComponent", "('mikra',)")?;
            let path = child(component.0, 0)?;
            let path = path.string()?.as_ptr();
            let interface = c"org.kde.kglobalaccel.Component".as_ptr();
            self.subscribe(KDE, path, interface, c"pressed", action);
            self.subscribe(KDE, path, interface, c"globalShortcutPressed", action);
            self.kde.set(true);
        }
        Some((g_variant_n_children(active.0) > 0).into())
    }
    unsafe fn bind(&self) -> Option<()> {
        let path = self.session.borrow();
        let session = path.as_ref()?;
        let args=format!("(objectpath '{session}', [('{}',{{'description': <'Show or hide Mikra'>, 'preferred_trigger': <'{}'>}})], '', {{'handle_token': <'mikra_bind'>}})", self.id.borrow(),self.trigger.borrow());
        self.call(PORTAL, DESKTOP, GLOBAL, c"BindShortcuts", &args)?;
        Some(())
    }
    unsafe fn register_portal(&self, key: u32, mods: u32) -> Option<i32> {
        let name = gdk_keyval_name(key);
        if name.is_null() {
            return None;
        }
        let mut trigger = String::new();
        for (i, prefix) in ["SHIFT+", "CTRL+", "ALT+", "LOGO+"].iter().enumerate() {
            if mods & (1 << i) != 0 {
                trigger.push_str(prefix)
            }
        }
        let name = CStr::from_ptr(name).to_str().ok()?;
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        trigger.push_str(name);
        *self.trigger.borrow_mut() = trigger;
        *self.id.borrow_mut() = format!("toggle_{key}_{mods}");
        if self.session.borrow().is_some() {
            self.bind()?;
            return Some(1);
        }
        if !self.portal.get() {
            let unique = g_dbus_connection_get_unique_name(self.bus.get());
            if unique.is_null() {
                return None;
            }
            let token = CStr::from_ptr(unique)
                .to_str()
                .ok()?
                .trim_start_matches(':')
                .replace('.', "_");
            let path = CString::new(format!(
                "/org/freedesktop/portal/desktop/request/{token}/mikra_cs"
            ))
            .ok()?;
            self.call(
                PORTAL,
                DESKTOP,
                c"org.freedesktop.host.portal.Registry".as_ptr(),
                c"Register",
                "('io.github.rudolf1517.Mikra',@a{sv} {})",
            );
            self.subscribe(PORTAL, DESKTOP, GLOBAL, c"Activated", action);
            self.subscribe(
                PORTAL,
                path.as_ptr(),
                c"org.freedesktop.portal.Request".as_ptr(),
                c"Response",
                created,
            );
            self.portal.set(true);
        }
        self.call(
            PORTAL,
            DESKTOP,
            GLOBAL,
            c"CreateSession",
            "({'handle_token': <'mikra_cs'>, 'session_handle_token': <'mikra_session'>},)",
        )?;
        Some(1)
    }
    pub(super) unsafe fn cleanup(&self) {
        let bus = self.bus.get();
        if bus.is_null() {
            return;
        }
        for token in self.subscriptions.borrow_mut().drain(..) {
            g_dbus_connection_signal_unsubscribe(bus, token)
        }
        if self.kde.get() {
            self.call(KDE, ROOT, ACCEL, c"setInactive", &format!("({ACTION},)"));
        }
        g_object_unref(bus);
    }
}
unsafe extern "C" fn created(_: Ptr, _: Str, _: Str, _: Str, _: Str, args: Ptr, _: Ptr) {
    if g_variant_is_of_type(args, c"(ua{sv})".as_ptr()) == 0 {
        return;
    }
    let Some(code) = child(args, 0) else { return };
    if g_variant_get_uint32(code.0) != 0 {
        return;
    }
    let Some(results) = child(args, 1) else {
        return;
    };
    let Some(path) = Variant::new(g_variant_lookup_value(
        results.0,
        c"session_handle".as_ptr(),
        NIL,
    )) else {
        return;
    };
    let Some(path) = path.string() else { return };
    if g_variant_is_object_path(path.as_ptr()) == 0 {
        return;
    }
    panel(|p| {
        *p.shortcuts.session.borrow_mut() = Some(path.to_string_lossy().into_owned());
        p.shortcuts.bind();
    });
}
unsafe extern "C" fn action(_: Ptr, _: Str, _: Str, _: Str, member: Str, args: Ptr, _: Ptr) {
    panel(|p| {
        let shortcuts = &p.shortcuts;
        let member = CStr::from_ptr(member);
        let index = if member == c"pressed" {
            shortcuts.modern.set(true);
            0
        } else {
            1
        };
        if member == c"globalShortcutPressed" && shortcuts.modern.get() {
            return;
        }
        let Some(value) = child(args, index) else {
            return;
        };
        let Some(id) = value.string() else { return };
        if member == c"Activated" {
            let Some(path) = child(args, 0) else { return };
            if id.to_bytes() != shortcuts.id.borrow().as_bytes()
                || path.string().and_then(|v| v.to_str().ok())
                    != shortcuts.session.borrow().as_deref()
            {
                return;
            }
        } else if id != c"toggle" {
            return;
        }
        p.toggle();
    })
}
pub unsafe fn ui_hotkey(key: u32, mods: u32) -> i32 {
    panel(|p| {
        let s = &p.shortcuts;
        p.hotkey.set((key, mods));
        if s.bus.get().is_null() {
            s.bus.set(g_bus_get_sync(2, NIL, NIL))
        }
        if s.bus.get().is_null() {
            return -1;
        }
        let Some(qt) = qt_key(key, mods) else {
            return 0;
        };
        s.register_kde(qt)
            .or_else(|| s.register_portal(key, mods))
            .unwrap_or(-1)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kde_and_portal_types() {
        let key = qt_key(32, 6).unwrap();
        assert_eq!(key, 0x0c000020);
        assert_eq!(qt_key(0xffc0, 0), Some(0x01000032));
        for (text,ty) in [(format!("({ACTION},[([{key}],)],uint32 6)"),c"(asa(ai)u)"),("({'handle_token': <'mikra_cs'>},)".into(),c"(a{sv})"),("(objectpath '/s', [('toggle',{'description': <'Mikra'>, 'preferred_trigger': <'ALT+space'>})], '', {'handle_token': <'mikra_bind'>})".into(),c"(oa(sa{sv})sa{sv})")]{
 let param=Variant::parse(&text).unwrap();
 assert_ne!(unsafe{g_variant_is_of_type(param.0,ty.as_ptr())},0);
 }
    }
}
