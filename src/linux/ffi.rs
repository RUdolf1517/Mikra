// Opaque GTK and GLib handles are only used on the application thread.
use std::ffi::{c_char, c_void};
pub type Ptr = *mut c_void;
pub type Str = *const c_char;
pub const NIL: Ptr = std::ptr::null_mut();
pub const NONE: Str = std::ptr::null();
pub type Signal = unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr);
extern "C" {
    pub fn gtk_application_new(arg0: Str, arg1: u32) -> Ptr;
    pub fn gtk_application_window_new(arg0: Ptr) -> Ptr;
    pub fn gtk_window_set_default_size(arg0: Ptr, arg1: i32, arg2: i32);
    pub fn gtk_window_set_focus(arg0: Ptr, arg1: Ptr);
    pub fn gtk_window_set_decorated(arg0: Ptr, arg1: i32);
    pub fn gtk_window_set_title(arg0: Ptr, arg1: Str);
    pub fn gtk_window_present(arg0: Ptr);
    pub fn gtk_window_set_child(arg0: Ptr, arg1: Ptr);
    pub fn gtk_layer_init_for_window(arg0: Ptr);
    pub fn gtk_layer_is_supported() -> i32;
    pub fn gtk_layer_set_namespace(arg0: Ptr, arg1: Str);
    pub fn gtk_layer_set_layer(arg0: Ptr, arg1: i32);
    pub fn gtk_layer_set_exclusive_zone(arg0: Ptr, arg1: i32);
    pub fn gtk_layer_set_keyboard_mode(arg0: Ptr, arg1: i32);
    pub fn gtk_css_provider_new() -> Ptr;
    pub fn gtk_css_provider_load_from_string(arg0: Ptr, arg1: Str);
    pub fn gtk_style_context_add_provider_for_display(arg0: Ptr, arg1: Ptr, arg2: u32);
    pub fn gtk_widget_get_display(arg0: Ptr) -> Ptr;
    pub fn gtk_widget_add_css_class(arg0: Ptr, arg1: Str);
    pub fn gtk_widget_remove_css_class(arg0: Ptr, arg1: Str);
    pub fn gtk_widget_set_visible(arg0: Ptr, arg1: i32);
    pub fn gtk_widget_get_visible(arg0: Ptr) -> i32;
    pub fn gtk_widget_grab_focus(arg0: Ptr) -> i32;
    pub fn gtk_widget_set_margin_top(arg0: Ptr, arg1: i32);
    pub fn gtk_widget_set_margin_bottom(arg0: Ptr, arg1: i32);
    pub fn gtk_widget_set_margin_start(arg0: Ptr, arg1: i32);
    pub fn gtk_widget_set_margin_end(arg0: Ptr, arg1: i32);
    pub fn gtk_widget_add_controller(arg0: Ptr, arg1: Ptr);
    pub fn gtk_event_controller_key_new() -> Ptr;
    pub fn gtk_event_controller_set_propagation_phase(arg0: Ptr, arg1: i32);
    pub fn gtk_box_new(arg0: i32, arg1: i32) -> Ptr;
    pub fn gtk_box_append(arg0: Ptr, arg1: Ptr);
    pub fn gtk_label_new(arg0: Str) -> Ptr;
    pub fn gtk_label_set_text(arg0: Ptr, arg1: Str);
    pub fn gtk_label_set_xalign(arg0: Ptr, arg1: f32);
    pub fn gtk_label_set_wrap(arg0: Ptr, arg1: i32);
    pub fn gtk_label_set_ellipsize(arg0: Ptr, arg1: i32);
    pub fn gtk_entry_new() -> Ptr;
    pub fn gtk_entry_set_placeholder_text(arg0: Ptr, arg1: Str);
    pub fn gtk_editable_get_text(arg0: Ptr) -> Str;
    pub fn gtk_editable_get_position(arg0: Ptr) -> i32;
    pub fn gtk_editable_set_text(arg0: Ptr, arg1: Str);
    pub fn gtk_editable_set_position(arg0: Ptr, arg1: i32);
    pub fn gdk_keyval_to_lower(arg0: u32) -> u32;
    pub fn gdk_keyval_name(arg0: u32) -> Str;
    pub fn gdk_display_map_keycode(
        arg0: Ptr,
        arg1: u32,
        keys: *mut Ptr,
        arg3: *mut *mut u32,
        arg4: *mut i32,
    ) -> i32;
    pub fn g_application_run(arg0: Ptr, arg1: i32, arg2: Ptr) -> i32;
    pub fn g_application_hold(arg0: Ptr);
    pub fn g_application_quit(arg0: Ptr);
    pub fn g_set_prgname(arg0: Str);
    pub fn g_timeout_add(arg0: u32, arg1: unsafe extern "C" fn(Ptr) -> i32, arg2: Ptr) -> u32;
    pub fn g_source_remove(arg0: u32) -> i32;
    pub fn g_signal_connect_data(
        arg0: Ptr,
        arg1: Str,
        arg2: *const c_void,
        arg3: Ptr,
        arg4: Ptr,
        arg5: u32,
    ) -> usize;
    pub fn g_object_unref(arg0: Ptr);
    pub fn g_free(arg0: Ptr);
    pub fn g_bus_get_sync(arg0: i32, arg1: Ptr, arg2: Ptr) -> Ptr;
    pub fn g_dbus_connection_get_unique_name(arg0: Ptr) -> Str;
    pub fn g_dbus_connection_call_sync(
        arg0: Ptr,
        arg1: Str,
        arg2: Str,
        arg3: Str,
        arg4: Str,
        arg5: Ptr,
        arg6: Ptr,
        arg7: i32,
        arg8: i32,
        arg9: Ptr,
        arg10: Ptr,
    ) -> Ptr;
    pub fn g_dbus_connection_signal_subscribe(
        arg0: Ptr,
        arg1: Str,
        arg2: Str,
        arg3: Str,
        arg4: Str,
        arg5: Str,
        arg6: i32,
        arg7: Signal,
        arg8: Ptr,
        arg9: Ptr,
    ) -> u32;
    pub fn g_dbus_connection_signal_unsubscribe(arg0: Ptr, arg1: u32);
    pub fn g_variant_parse(arg0: Ptr, arg1: Str, arg2: Str, arg3: Ptr, arg4: Ptr) -> Ptr;
    pub fn g_variant_n_children(arg0: Ptr) -> usize;
    pub fn g_variant_get_child_value(arg0: Ptr, arg1: usize) -> Ptr;
    pub fn g_variant_get_string(arg0: Ptr, arg1: Ptr) -> Str;
    pub fn g_variant_get_uint32(arg0: Ptr) -> u32;
    pub fn g_variant_lookup_value(arg0: Ptr, arg1: Str, arg2: Ptr) -> Ptr;
    pub fn g_variant_is_of_type(arg0: Ptr, arg1: Str) -> i32;
    pub fn g_variant_is_object_path(arg0: Str) -> i32;
    pub fn g_variant_unref(arg0: Ptr);
}
