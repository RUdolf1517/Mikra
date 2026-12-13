// Opaque GTK and GLib handles are only used on the application thread.
use std::ffi::{c_char, c_void};
pub type Ptr = *mut c_void;
pub type Str = *const c_char;
pub const NIL: Ptr = std::ptr::null_mut();
pub const NONE: Str = std::ptr::null();
pub type Signal = unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr);
extern "C" {
    pub fn gtk_application_new(application_id: Str, flags: u32) -> Ptr;
    pub fn gtk_application_window_new(application: Ptr) -> Ptr;
    pub fn gtk_window_set_default_size(window: Ptr, width: i32, height: i32);
    pub fn gtk_window_set_focus(window: Ptr, focus: Ptr);
    pub fn gtk_window_set_decorated(window: Ptr, decorated: i32);
    pub fn gtk_window_set_title(window: Ptr, title: Str);
    pub fn gtk_window_present(window: Ptr);
    pub fn gtk_window_set_child(window: Ptr, child: Ptr);
    pub fn gtk_layer_init_for_window(window: Ptr);
    pub fn gtk_layer_is_supported() -> i32;
    pub fn gtk_layer_set_namespace(window: Ptr, namespace: Str);
    pub fn gtk_layer_set_layer(window: Ptr, layer: i32);
    pub fn gtk_layer_set_exclusive_zone(window: Ptr, zone: i32);
    pub fn gtk_layer_set_keyboard_mode(window: Ptr, mode: i32);
    pub fn gtk_css_provider_new() -> Ptr;
    pub fn gtk_css_provider_load_from_string(provider: Ptr, css: Str);
    pub fn gtk_style_context_add_provider_for_display(display: Ptr, provider: Ptr, priority: u32);
    pub fn gtk_widget_get_display(widget: Ptr) -> Ptr;
    pub fn gtk_widget_add_css_class(widget: Ptr, class: Str);
    pub fn gtk_widget_remove_css_class(widget: Ptr, class: Str);
    pub fn gtk_widget_set_visible(widget: Ptr, visible: i32);
    pub fn gtk_widget_get_visible(widget: Ptr) -> i32;
    pub fn gtk_widget_grab_focus(widget: Ptr) -> i32;
    pub fn gtk_widget_set_margin_top(widget: Ptr, margin: i32);
    pub fn gtk_widget_set_margin_bottom(widget: Ptr, margin: i32);
    pub fn gtk_widget_set_margin_start(widget: Ptr, margin: i32);
    pub fn gtk_widget_set_margin_end(widget: Ptr, margin: i32);
    pub fn gtk_widget_add_controller(widget: Ptr, controller: Ptr);
    pub fn gtk_event_controller_key_new() -> Ptr;
    pub fn gtk_event_controller_set_propagation_phase(controller: Ptr, phase: i32);
    pub fn gtk_box_new(orientation: i32, spacing: i32) -> Ptr;
    pub fn gtk_box_append(container: Ptr, child: Ptr);
    pub fn gtk_label_new(text: Str) -> Ptr;
    pub fn gtk_label_set_text(label: Ptr, text: Str);
    pub fn gtk_label_set_xalign(label: Ptr, align: f32);
    pub fn gtk_label_set_wrap(label: Ptr, wrap: i32);
    pub fn gtk_label_set_ellipsize(label: Ptr, mode: i32);
    pub fn gtk_entry_new() -> Ptr;
    pub fn gtk_entry_set_placeholder_text(entry: Ptr, text: Str);
    pub fn gtk_editable_get_text(editable: Ptr) -> Str;
    pub fn gtk_editable_get_position(editable: Ptr) -> i32;
    pub fn gtk_editable_set_text(editable: Ptr, text: Str);
    pub fn gtk_editable_set_position(editable: Ptr, position: i32);
    pub fn gdk_keyval_to_lower(key: u32) -> u32;
    pub fn gdk_keyval_name(key: u32) -> Str;
    pub fn gdk_display_map_keycode(
        display: Ptr,
        keycode: u32,
        keys: *mut Ptr,
        values: *mut *mut u32,
        count: *mut i32,
    ) -> i32;
    pub fn g_application_run(application: Ptr, argc: i32, argv: Ptr) -> i32;
    pub fn g_application_hold(application: Ptr);
    pub fn g_application_quit(application: Ptr);
    pub fn g_set_prgname(name: Str);
    pub fn g_timeout_add(
        interval_ms: u32,
        callback: unsafe extern "C" fn(Ptr) -> i32,
        data: Ptr,
    ) -> u32;
    pub fn g_source_remove(source_id: u32) -> i32;
    pub fn g_signal_connect_data(
        instance: Ptr,
        signal: Str,
        callback: *const c_void,
        data: Ptr,
        destroy: Ptr,
        flags: u32,
    ) -> usize;
    pub fn g_object_unref(object: Ptr);
    pub fn g_free(memory: Ptr);
    pub fn g_bus_get_sync(bus_type: i32, cancellable: Ptr, error: Ptr) -> Ptr;
    pub fn g_dbus_connection_get_unique_name(connection: Ptr) -> Str;
    pub fn g_dbus_connection_call_sync(
        connection: Ptr,
        bus_name: Str,
        path: Str,
        interface: Str,
        method: Str,
        parameters: Ptr,
        reply_type: Ptr,
        flags: i32,
        timeout_ms: i32,
        cancellable: Ptr,
        error: Ptr,
    ) -> Ptr;
    pub fn g_dbus_connection_signal_subscribe(
        connection: Ptr,
        sender: Str,
        interface: Str,
        member: Str,
        path: Str,
        first_argument: Str,
        flags: i32,
        callback: Signal,
        data: Ptr,
        destroy: Ptr,
    ) -> u32;
    pub fn g_dbus_connection_signal_unsubscribe(connection: Ptr, subscription: u32);
    pub fn g_variant_parse(expected_type: Ptr, text: Str, limit: Str, end: Ptr, error: Ptr) -> Ptr;
    pub fn g_variant_n_children(value: Ptr) -> usize;
    pub fn g_variant_get_child_value(value: Ptr, index: usize) -> Ptr;
    pub fn g_variant_get_string(value: Ptr, length: Ptr) -> Str;
    pub fn g_variant_get_uint32(value: Ptr) -> u32;
    pub fn g_variant_lookup_value(dictionary: Ptr, key: Str, expected_type: Ptr) -> Ptr;
    pub fn g_variant_is_of_type(value: Ptr, expected_type: Str) -> i32;
    pub fn g_variant_is_object_path(path: Str) -> i32;
    pub fn g_variant_unref(value: Ptr);
}
