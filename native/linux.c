#include <gtk/gtk.h>
#include <gtk4-layer-shell.h>
#include <string.h>
#include "ui.h"

static void *app_state;
static GtkApplication *application;
static GtkWindow *window;
static GtkEntry *field;
static GtkLabel *status_label;
static GtkLabel *hint_label;
static GtkLabel *labels[9];
static unsigned row_count;
static unsigned window_width;
static unsigned hotkey_key;
static unsigned hotkey_mods;
static int start_hidden;
static guint timer;
static gboolean updating;

static GDBusConnection *session_bus;
static char *kde_component_path;
static guint kde_sub_pressed;
static guint kde_sub_legacy;
static gboolean kde_v2_events;

static char *portal_session_path;
static char *portal_shortcut_id;
static char *portal_trigger;
static guint portal_sub_activated;
static guint portal_sub_response;

static const char *const kde_action_id[] = {
    "mikra", "toggle", "Mikra", "Show or hide Mikra", NULL
};

static void sync_editor(void) {
    if (updating || !window || !gtk_widget_get_visible(GTK_WIDGET(window))) return;
    const char *text = gtk_editable_get_text(GTK_EDITABLE(field));
    if (!text) return;
    int cursor = gtk_editable_get_position(GTK_EDITABLE(field));
    glong chars = g_utf8_strlen(text, -1);
    if (cursor < 0) cursor = 0;
    if (cursor > chars) cursor = (int)chars;
    mikra_change(app_state, text, (size_t)(g_utf8_offset_to_pointer(text, cursor) - text));
}

static void field_changed(GtkEditable *editable, gpointer data) {
    (void)editable;
    (void)data;
    sync_editor();
}

static void caret_changed(GObject *editable, GParamSpec *property, gpointer data) {
    (void)editable;
    (void)property;
    (void)data;
    sync_editor();
}

void ui_rows(const char *const *items, size_t count, size_t selected) {
    for (unsigned i = 0; i < row_count; i++) {
        if (i < count) {
            char *text = g_strconcat(
                i == selected ? "\xe2\x81\xa6›  \xe2\x81\xa8" : "\xe2\x81\xa6    \xe2\x81\xa8",
                items[i], "\xe2\x81\xa9\xe2\x81\xa9", NULL);
            gtk_label_set_text(labels[i], text);
            g_free(text);
            if (i == selected) {
                gtk_widget_add_css_class(GTK_WIDGET(labels[i]), "selected");
            } else {
                gtk_widget_remove_css_class(GTK_WIDGET(labels[i]), "selected");
            }
        }
        gtk_widget_set_visible(GTK_WIDGET(labels[i]), i < count);
    }
}

void ui_status(const char *text) {
    gtk_label_set_text(status_label, text);
    gtk_widget_set_visible(GTK_WIDGET(status_label), *text != '\0');
}

void ui_hint(const char *text) {
    gtk_label_set_text(hint_label, text);
}

void ui_set_text(const char *text, size_t caret) {
    updating = TRUE;
    gtk_editable_set_text(GTK_EDITABLE(field), text);
    gtk_editable_set_position(GTK_EDITABLE(field), (int)g_utf8_pointer_to_offset(text, text + caret));
    updating = FALSE;
}

void ui_show(void) {
    if (!window || gtk_widget_get_visible(GTK_WIDGET(window))) return;
    updating = TRUE;
    gtk_layer_set_keyboard_mode(window, GTK_LAYER_SHELL_KEYBOARD_MODE_EXCLUSIVE);
    gtk_window_present(window);
    gtk_widget_grab_focus(GTK_WIDGET(field));
    gtk_editable_set_position(GTK_EDITABLE(field), -1);
    updating = FALSE;
}

void ui_hide(void) {
    if (!window) return;
    gtk_layer_set_keyboard_mode(window, GTK_LAYER_SHELL_KEYBOARD_MODE_NONE);
    gtk_widget_set_visible(GTK_WIDGET(window), FALSE);
}

static void toggle_panel(void) {
    if (!window) return;
    if (gtk_widget_get_visible(GTK_WIDGET(window))) {
        sync_editor();
        ui_hide();
    } else {
        ui_show();
    }
}

void ui_quit(void) {
    ui_hide();
    g_application_quit(G_APPLICATION(application));
}

static gint32 qt_key_from_mikra(unsigned key, unsigned modifiers) {
    gint32 qt = 0;
    if (key >= 'a' && key <= 'z') {
        qt = (gint32)(key - 'a' + 'A');
    } else if (key >= 0x20 && key <= 0x7e) {
        qt = (gint32)key;
    } else if (key >= 0xffbe && key <= 0xffc9) {
        qt = (gint32)(0x01000030u + (key - 0xffbeu));
    } else {
        switch (key) {
            case 0xff1b: qt = 0x01000000; break;
            case 0xff09: qt = 0x01000001; break;
            case 0xff08: qt = 0x01000003; break;
            case 0xff0d: qt = 0x01000004; break;
            case 0xffff: qt = 0x01000007; break;
            case 0xff50: qt = 0x01000010; break;
            case 0xff57: qt = 0x01000011; break;
            case 0xff51: qt = 0x01000012; break;
            case 0xff52: qt = 0x01000013; break;
            case 0xff53: qt = 0x01000014; break;
            case 0xff54: qt = 0x01000015; break;
            case 0xff55: qt = 0x01000016; break;
            case 0xff56: qt = 0x01000017; break;
            default: return 0;
        }
    }
    if (modifiers & 1) qt |= 0x02000000;
    if (modifiers & 2) qt |= 0x04000000;
    if (modifiers & 4) qt |= 0x08000000;
    if (modifiers & 8) qt |= 0x10000000;
    return qt;
}

static GVariant *build_qt_keys(gint32 qt_key) {
    GVariantBuilder outer;
    g_variant_builder_init(&outer, G_VARIANT_TYPE("a(ai)"));
    GVariantBuilder inner;
    g_variant_builder_init(&inner, G_VARIANT_TYPE("ai"));
    g_variant_builder_add(&inner, "i", qt_key);
    g_variant_builder_add(&outer, "(ai)", &inner);
    return g_variant_builder_end(&outer);
}

static void kde_pressed_signal(GDBusConnection *connection, const gchar *sender,
                               const gchar *object_path, const gchar *interface_name,
                               const gchar *signal_name, GVariant *parameters, gpointer data) {
    (void)connection;
    (void)sender;
    (void)object_path;
    (void)interface_name;
    (void)signal_name;
    (void)data;
    if (!parameters || g_variant_n_children(parameters) < 1) return;
    GVariant *child = g_variant_get_child_value(parameters, 0);
    const char *action = g_variant_is_of_type(child, G_VARIANT_TYPE_STRING)
        ? g_variant_get_string(child, NULL) : NULL;
    kde_v2_events = TRUE;
    gboolean toggle = action && strcmp(action, "toggle") == 0;
    g_variant_unref(child);
    if (toggle) toggle_panel();
}

static void kde_legacy_signal(GDBusConnection *connection, const gchar *sender,
                              const gchar *object_path, const gchar *interface_name,
                              const gchar *signal_name, GVariant *parameters, gpointer data) {
    (void)connection;
    (void)sender;
    (void)object_path;
    (void)interface_name;
    (void)signal_name;
    (void)data;
    if (kde_v2_events || !parameters || g_variant_n_children(parameters) < 2) return;
    GVariant *child = g_variant_get_child_value(parameters, 1);
    const char *action = g_variant_is_of_type(child, G_VARIANT_TYPE_STRING)
        ? g_variant_get_string(child, NULL) : NULL;
    gboolean toggle = action && strcmp(action, "toggle") == 0;
    g_variant_unref(child);
    if (toggle) toggle_panel();
}

static int register_kde_shortcut(unsigned key, unsigned modifiers) {
    gint32 qt_key = qt_key_from_mikra(key, modifiers);
    if (!qt_key) return 0;
    if (!session_bus) session_bus = g_bus_get_sync(G_BUS_TYPE_SESSION, NULL, NULL);
    if (!session_bus) return -1;

    GVariant *reg = g_dbus_connection_call_sync(
        session_bus, "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel",
        "doRegister", g_variant_new("(^as)", kde_action_id), NULL,
        G_DBUS_CALL_FLAGS_NONE, 1500, NULL, NULL);
    if (!reg) return -1;
    g_variant_unref(reg);

    GVariant *def = g_dbus_connection_call_sync(
        session_bus, "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel",
        "setShortcutKeys", g_variant_new("(^as@a(ai)u)", kde_action_id, build_qt_keys(qt_key), 8u),
        G_VARIANT_TYPE("(a(ai))"), G_DBUS_CALL_FLAGS_NONE, 1500, NULL, NULL);
    if (def) g_variant_unref(def);

    GVariant *reply = g_dbus_connection_call_sync(
        session_bus, "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel",
        "setShortcutKeys", g_variant_new("(^as@a(ai)u)", kde_action_id, build_qt_keys(qt_key), 6u),
        G_VARIANT_TYPE("(a(ai))"), G_DBUS_CALL_FLAGS_NONE, 1500, NULL, NULL);
    if (!reply) return -1;

    GVariant *active = g_variant_get_child_value(reply, 0);
    gsize count = g_variant_n_children(active);
    g_variant_unref(active);
    g_variant_unref(reply);

    if (!kde_component_path) {
        GVariant *comp = g_dbus_connection_call_sync(
            session_bus, "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel",
            "getComponent", g_variant_new("(s)", "mikra"), G_VARIANT_TYPE("(o)"),
            G_DBUS_CALL_FLAGS_NONE, 1500, NULL, NULL);
        if (comp) {
            g_variant_get(comp, "(o)", &kde_component_path);
            g_variant_unref(comp);
            kde_sub_pressed = g_dbus_connection_signal_subscribe(
                session_bus, "org.kde.kglobalaccel", "org.kde.kglobalaccel.Component",
                "pressed", kde_component_path, NULL, G_DBUS_SIGNAL_FLAGS_NONE,
                kde_pressed_signal, NULL, NULL);
            kde_sub_legacy = g_dbus_connection_signal_subscribe(
                session_bus, "org.kde.kglobalaccel", "org.kde.kglobalaccel.Component",
                "globalShortcutPressed", kde_component_path, NULL, G_DBUS_SIGNAL_FLAGS_NONE,
                kde_legacy_signal, NULL, NULL);
        }
    }
    return count > 0 ? 1 : 0;
}

static char *format_xdg_trigger(unsigned key, unsigned modifiers) {
    const char *name = gdk_keyval_name(key);
    if (!name || !*name) return NULL;
    GString *out = g_string_new(NULL);
    if (modifiers & 1) g_string_append(out, "SHIFT+");
    if (modifiers & 2) g_string_append(out, "CTRL+");
    if (modifiers & 4) g_string_append(out, "ALT+");
    if (modifiers & 8) g_string_append(out, "LOGO+");
    g_string_append(out, name);
    return g_string_free(out, FALSE);
}

static void portal_bind_current(void) {
    if (!session_bus || !portal_session_path || !portal_shortcut_id || !portal_trigger) return;
    GVariantBuilder shortcuts;
    g_variant_builder_init(&shortcuts, G_VARIANT_TYPE("a(sa{sv})"));
    GVariantBuilder meta;
    g_variant_builder_init(&meta, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&meta, "{sv}", "description", g_variant_new_string("Show or hide Mikra"));
    g_variant_builder_add(&meta, "{sv}", "preferred_trigger", g_variant_new_string(portal_trigger));
    g_variant_builder_add(&shortcuts, "(sa{sv})", portal_shortcut_id, &meta);

    GVariantBuilder options;
    g_variant_builder_init(&options, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&options, "{sv}", "handle_token", g_variant_new_string("mikra_bind"));

    g_dbus_connection_call(
        session_bus, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.GlobalShortcuts", "BindShortcuts",
        g_variant_new("(oa(sa{sv})sa{sv})", portal_session_path, &shortcuts, "", &options),
        NULL, G_DBUS_CALL_FLAGS_NONE, 15000, NULL, NULL, NULL);
}

static void portal_session_response(GDBusConnection *connection, const gchar *sender,
                                    const gchar *object_path, const gchar *interface_name,
                                    const gchar *signal_name, GVariant *parameters, gpointer data) {
    (void)connection;
    (void)sender;
    (void)object_path;
    (void)interface_name;
    (void)signal_name;
    (void)data;
    if (portal_sub_response && session_bus) {
        g_dbus_connection_signal_unsubscribe(session_bus, portal_sub_response);
        portal_sub_response = 0;
    }
    guint32 code = 1;
    GVariant *results = NULL;
    if (!parameters || !g_variant_is_of_type(parameters, G_VARIANT_TYPE("(ua{sv})"))) return;
    g_variant_get(parameters, "(u@a{sv})", &code, &results);
    if (code == 0 && results) {
        const char *handle = NULL;
        if ((g_variant_lookup(results, "session_handle", "&s", &handle)
             || g_variant_lookup(results, "session_handle", "&o", &handle)) && handle) {
            g_free(portal_session_path);
            portal_session_path = g_strdup(handle);
            portal_bind_current();
        }
    }
    if (results) g_variant_unref(results);
}

static void portal_activated_signal(GDBusConnection *connection, const gchar *sender,
                                    const gchar *object_path, const gchar *interface_name,
                                    const gchar *signal_name, GVariant *parameters, gpointer data) {
    (void)connection;
    (void)sender;
    (void)object_path;
    (void)interface_name;
    (void)signal_name;
    (void)data;
    if (!parameters || g_variant_n_children(parameters) < 2) return;
    GVariant *child = g_variant_get_child_value(parameters, 1);
    const char *id = g_variant_is_of_type(child, G_VARIANT_TYPE_STRING)
        ? g_variant_get_string(child, NULL) : NULL;
    gboolean toggle = id && portal_shortcut_id && strcmp(id, portal_shortcut_id) == 0;
    g_variant_unref(child);
    if (toggle) toggle_panel();
}

static int register_portal_shortcut(unsigned key, unsigned modifiers) {
    if (!session_bus) session_bus = g_bus_get_sync(G_BUS_TYPE_SESSION, NULL, NULL);
    if (!session_bus) return -1;
    const char *unique = g_dbus_connection_get_unique_name(session_bus);
    if (!unique) return -1;

    char *trigger = format_xdg_trigger(key, modifiers);
    if (!trigger) return 0;
    g_free(portal_trigger);
    portal_trigger = trigger;
    g_free(portal_shortcut_id);
    portal_shortcut_id = g_strdup_printf("toggle_%u_%u", key, modifiers);

    if (!portal_sub_activated) {
        GVariantBuilder empty;
        g_variant_builder_init(&empty, G_VARIANT_TYPE("a{sv}"));
        GVariant *host = g_dbus_connection_call_sync(
            session_bus, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
            "org.freedesktop.host.portal.Registry", "Register",
            g_variant_new("(sa{sv})", "io.github.rudolf1517.Mikra", &empty),
            NULL, G_DBUS_CALL_FLAGS_NONE, 1000, NULL, NULL);
        if (host) g_variant_unref(host);

        portal_sub_activated = g_dbus_connection_signal_subscribe(
            session_bus, "org.freedesktop.portal.Desktop",
            "org.freedesktop.portal.GlobalShortcuts", "Activated",
            "/org/freedesktop/portal/desktop", NULL, G_DBUS_SIGNAL_FLAGS_NONE,
            portal_activated_signal, NULL, NULL);
    }

    if (portal_session_path) {
        portal_bind_current();
        return 1;
    }

    char *sender_token = g_strdup(unique[0] == ':' ? unique + 1 : unique);
    g_strdelimit(sender_token, ".", '_');
    char *request_path = g_strdup_printf(
        "/org/freedesktop/portal/desktop/request/%s/mikra_cs", sender_token);
    g_free(sender_token);

    if (portal_sub_response) {
        g_dbus_connection_signal_unsubscribe(session_bus, portal_sub_response);
    }
    portal_sub_response = g_dbus_connection_signal_subscribe(
        session_bus, "org.freedesktop.portal.Desktop", "org.freedesktop.portal.Request",
        "Response", request_path, NULL, G_DBUS_SIGNAL_FLAGS_NONE,
        portal_session_response, NULL, NULL);
    g_free(request_path);

    GVariantBuilder options;
    g_variant_builder_init(&options, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&options, "{sv}", "handle_token", g_variant_new_string("mikra_cs"));
    g_variant_builder_add(&options, "{sv}", "session_handle_token", g_variant_new_string("mikra_session"));

    GVariant *reply = g_dbus_connection_call_sync(
        session_bus, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.GlobalShortcuts", "CreateSession",
        g_variant_new("(a{sv})", &options), G_VARIANT_TYPE("(o)"),
        G_DBUS_CALL_FLAGS_NONE, 1500, NULL, NULL);
    if (!reply) return -1;
    g_variant_unref(reply);
    return 1;
}

int ui_hotkey(unsigned hotkey, unsigned modifiers) {
    hotkey_key = gdk_keyval_to_lower(hotkey);
    hotkey_mods = modifiers;
    int status = register_kde_shortcut(hotkey_key, hotkey_mods);
    if (status < 0) status = register_portal_shortcut(hotkey_key, hotkey_mods);
    return status;
}

static gboolean key_pressed(GtkEventControllerKey *controller, guint key, guint keycode,
                            GdkModifierType flags, gpointer data) {
    (void)data;
    unsigned super = (flags & GDK_SUPER_MASK)
        || ((flags & GDK_META_MASK) && !(flags & GDK_ALT_MASK));
    unsigned mods = (!!(flags & GDK_SHIFT_MASK)) | (!!(flags & GDK_CONTROL_MASK) << 1)
        | (!!(flags & GDK_ALT_MASK) << 2) | (!!super << 3);
    switch (key) {
        case GDK_KEY_ISO_Left_Tab: key = GDK_KEY_Tab; break;
        case GDK_KEY_KP_Enter: key = GDK_KEY_Return; break;
        case GDK_KEY_KP_Up: key = GDK_KEY_Up; break;
        case GDK_KEY_KP_Down: key = GDK_KEY_Down; break;
        case GDK_KEY_KP_Left: key = GDK_KEY_Left; break;
        case GDK_KEY_KP_Right: key = GDK_KEY_Right; break;
        default: key = gdk_keyval_to_lower(key); break;
    }
    sync_editor();
    if (hotkey_key && key == hotkey_key && mods == hotkey_mods) {
        ui_hide();
        return TRUE;
    }
    if (mikra_key(app_state, key, mods)) return TRUE;

    // Make configured ASCII shortcuts work while a non-Latin layout (such as Russian or Hebrew) is active.
    if (!(mods & (2 | 4 | 8))) {
        return FALSE;
    }
    GdkDisplay *display = gtk_widget_get_display(gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(controller)));
    GdkKeymapKey *keys = NULL;
    guint *values = NULL;
    int length = 0;
    gboolean handled = FALSE;
    if (gdk_display_map_keycode(display, keycode, &keys, &values, &length)) {
        for (int i = 0; i < length; i++) {
            guint candidate = gdk_keyval_to_lower(values[i]);
            if (candidate >= 0x21 && candidate <= 0x7e) {
                if (hotkey_key && candidate == hotkey_key && mods == hotkey_mods) {
                    ui_hide();
                    handled = TRUE;
                    break;
                }
                if (mikra_key(app_state, candidate, mods)) {
                    handled = TRUE;
                    break;
                }
            }
        }
    }
    g_free(keys);
    g_free(values);
    return handled;
}

static gboolean tick(gpointer data) {
    (void)data;
    mikra_tick(app_state, window && gtk_widget_get_visible(GTK_WIDGET(window)));
    return G_SOURCE_CONTINUE;
}

static gboolean close_request(GtkWindow *active, gpointer data) {
    (void)active;
    (void)data;
    ui_hide();
    return TRUE;
}

static gboolean create_window(GtkApplication *app) {
    if (!gtk_layer_is_supported()) {
        g_printerr("Mikra: GTK Layer Shell is unavailable. Run in a KDE Plasma Wayland session.\n");
        return FALSE;
    }
    window = GTK_WINDOW(gtk_application_window_new(app));
    gtk_window_set_title(window, "Mikra");
    gtk_window_set_decorated(window, FALSE);
    gtk_window_set_default_size(window, (int)window_width, -1);
    gtk_layer_init_for_window(window);
    gtk_layer_set_namespace(window, "mikra");
    gtk_layer_set_layer(window, GTK_LAYER_SHELL_LAYER_OVERLAY);
    gtk_layer_set_exclusive_zone(window, -1);
    g_signal_connect(window, "close-request", G_CALLBACK(close_request), NULL);

    GtkCssProvider *css = gtk_css_provider_new();
    gtk_css_provider_load_from_string(css,
        "window.mikra { background-color: @theme_base_color; border: 1px solid alpha(@theme_fg_color, .20);"
        "border-radius: 16px; }"
        ".mikra entry { font-size: 19px; padding: 8px; }"
        ".mikra .choice { padding: 4px 8px; font-size: 14px; }"
        ".mikra .choice.selected { border-radius: 6px; background-color: alpha(@theme_selected_bg_color, .24);"
        "font-weight: bold; }");
    gtk_style_context_add_provider_for_display(gtk_widget_get_display(GTK_WIDGET(window)),
        GTK_STYLE_PROVIDER(css), GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    g_object_unref(css);
    gtk_widget_add_css_class(GTK_WIDGET(window), "mikra");

    GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 5);
    gtk_widget_set_margin_start(box, 16);
    gtk_widget_set_margin_end(box, 16);
    gtk_widget_set_margin_top(box, 16);
    gtk_widget_set_margin_bottom(box, 16);
    gtk_window_set_child(window, box);

    field = GTK_ENTRY(gtk_entry_new());
    gtk_entry_set_placeholder_text(field, "Type text to speak");
    gtk_entry_set_input_purpose(field, GTK_INPUT_PURPOSE_FREE_FORM);
    gtk_box_append(GTK_BOX(box), GTK_WIDGET(field));
    gtk_window_set_focus(window, GTK_WIDGET(field));
    g_signal_connect(field, "changed", G_CALLBACK(field_changed), NULL);
    g_signal_connect(field, "notify::cursor-position", G_CALLBACK(caret_changed), NULL);

    for (unsigned i = 0; i < row_count; i++) {
        labels[i] = GTK_LABEL(gtk_label_new(NULL));
        gtk_label_set_xalign(labels[i], 0);
        gtk_label_set_ellipsize(labels[i], PANGO_ELLIPSIZE_END);
        gtk_widget_add_css_class(GTK_WIDGET(labels[i]), "choice");
        gtk_box_append(GTK_BOX(box), GTK_WIDGET(labels[i]));
        gtk_widget_set_visible(GTK_WIDGET(labels[i]), FALSE);
    }
    hint_label = GTK_LABEL(gtk_label_new(NULL));
    gtk_label_set_xalign(hint_label, 0);
    gtk_label_set_wrap(hint_label, TRUE);
    gtk_widget_add_css_class(GTK_WIDGET(hint_label), "dim-label");
    gtk_box_append(GTK_BOX(box), GTK_WIDGET(hint_label));
    status_label = GTK_LABEL(gtk_label_new(NULL));
    gtk_label_set_xalign(status_label, 0);
    gtk_label_set_wrap(status_label, TRUE);
    gtk_label_set_wrap_mode(status_label, PANGO_WRAP_WORD_CHAR);
    gtk_widget_add_css_class(GTK_WIDGET(status_label), "dim-label");
    gtk_box_append(GTK_BOX(box), GTK_WIDGET(status_label));
    gtk_widget_set_visible(GTK_WIDGET(status_label), FALSE);

    GtkEventController *keys = gtk_event_controller_key_new();
    gtk_event_controller_set_propagation_phase(keys, GTK_PHASE_CAPTURE);
    g_signal_connect(keys, "key-pressed", G_CALLBACK(key_pressed), NULL);
    gtk_widget_add_controller(GTK_WIDGET(window), keys);
    g_application_hold(G_APPLICATION(app));
    timer = g_timeout_add(60, tick, NULL);
    mikra_ready(app_state);
    return TRUE;
}

static int startup_failed;
static void activate(GtkApplication *app, gpointer data) {
    (void)data;
    if (!window) {
        if (!create_window(app)) {
            startup_failed = 1;
            g_application_quit(G_APPLICATION(app));
            return;
        }
        if (start_hidden) {
            start_hidden = 0;
            return;
        }
    }
    toggle_panel();
}

static void cleanup_shortcuts(void) {
    if (!session_bus) return;
    if (kde_component_path) {
        if (kde_sub_pressed) g_dbus_connection_signal_unsubscribe(session_bus, kde_sub_pressed);
        if (kde_sub_legacy) g_dbus_connection_signal_unsubscribe(session_bus, kde_sub_legacy);
        GVariant *inactive = g_dbus_connection_call_sync(
            session_bus, "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel",
            "setInactive", g_variant_new("(^as)", kde_action_id), NULL,
            G_DBUS_CALL_FLAGS_NO_AUTO_START, 500, NULL, NULL);
        if (inactive) g_variant_unref(inactive);
        g_free(kde_component_path);
        kde_component_path = NULL;
    }
    if (portal_sub_activated) g_dbus_connection_signal_unsubscribe(session_bus, portal_sub_activated);
    if (portal_sub_response) g_dbus_connection_signal_unsubscribe(session_bus, portal_sub_response);
    g_free(portal_session_path);
    g_free(portal_shortcut_id);
    g_free(portal_trigger);
    portal_session_path = NULL;
    portal_shortcut_id = NULL;
    portal_trigger = NULL;
    g_object_unref(session_bus);
    session_bus = NULL;
}

int ui_run(void *state, unsigned width, unsigned rows, unsigned hotkey, unsigned modifiers, int background) {
    app_state = state;
    window_width = width;
    row_count = rows;
    hotkey_key = gdk_keyval_to_lower(hotkey);
    hotkey_mods = modifiers;
    start_hidden = background;
    g_set_prgname("mikra");
    application = gtk_application_new("io.github.rudolf1517.Mikra", G_APPLICATION_DEFAULT_FLAGS);
    g_signal_connect(application, "activate", G_CALLBACK(activate), NULL);
    int result = g_application_run(G_APPLICATION(application), 0, NULL);
    if (timer) g_source_remove(timer);
    if (window) cleanup_shortcuts();
    g_object_unref(application);
    return startup_failed ? startup_failed : result;
}
