#include <gtk/gtk.h>
#include <gtk4-layer-shell.h>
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
static guint timer;
static gboolean updating;

static void sync_editor(void) {
    if (updating || !window || !gtk_widget_get_visible(GTK_WIDGET(window))) return;
    const char *text = gtk_editable_get_text(GTK_EDITABLE(field));
    int cursor = gtk_editable_get_position(GTK_EDITABLE(field));
    mikra_change(app_state, text, g_utf8_offset_to_pointer(text, cursor) - text);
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
            char *text = g_strconcat(i == selected ? "›  " : "    ", items[i], NULL);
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

void ui_caption(const char *placeholder, const char *hint) {
    gtk_entry_set_placeholder_text(field, placeholder);
    gtk_label_set_text(hint_label, hint);
}

void ui_select_text(void) {
    updating = TRUE;
    gtk_editable_select_region(GTK_EDITABLE(field), 0, -1);
    updating = FALSE;
}

void ui_width(unsigned width) {
    gtk_window_set_default_size(window, (int)width, -1);
}

int ui_reserve_hotkey(unsigned key, unsigned modifiers) {
    (void)key;
    (void)modifiers;
    return 0;
}

void ui_finish_hotkey(int commit) {
    (void)commit;
}

void ui_set_text(const char *text, size_t caret) {
    updating = TRUE;
    gtk_editable_set_text(GTK_EDITABLE(field), text);
    gtk_editable_set_position(GTK_EDITABLE(field), (int)g_utf8_pointer_to_offset(text, text + caret));
    updating = FALSE;
}

void ui_show(void) {
    if (gtk_widget_get_visible(GTK_WIDGET(window))) return;
    updating = TRUE;
    gtk_layer_set_keyboard_mode(window, GTK_LAYER_SHELL_KEYBOARD_MODE_EXCLUSIVE);
    gtk_window_present(window);
    gtk_widget_grab_focus(GTK_WIDGET(field));
    gtk_editable_set_position(GTK_EDITABLE(field), -1);
    updating = FALSE;
}

void ui_hide(void) {
    gtk_layer_set_keyboard_mode(window, GTK_LAYER_SHELL_KEYBOARD_MODE_NONE);
    gtk_widget_set_visible(GTK_WIDGET(window), FALSE);
}

void ui_quit(void) {
    ui_hide();
    g_application_quit(G_APPLICATION(application));
}

static gboolean key_pressed(GtkEventControllerKey *controller, guint key, guint keycode,
                            GdkModifierType flags, gpointer data) {
    (void)data;
    unsigned mods = (!!(flags & GDK_SHIFT_MASK)) | (!!(flags & GDK_CONTROL_MASK) << 1)
        | (!!(flags & GDK_ALT_MASK) << 2) | (!!(flags & GDK_SUPER_MASK) << 3);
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
    if (mikra_key(app_state, key, mods)) return TRUE;

    // Make configured Latin or digit shortcuts work while the Russian layout is active.
    if (!(mods & (2 | 4 | 8)) || (key >= 'a' && key <= 'z') || (key >= '0' && key <= '9')) {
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
            if (((candidate >= 'a' && candidate <= 'z') || (candidate >= '0' && candidate <= '9'))
                && mikra_key(app_state, candidate, mods)) {
                handled = TRUE;
                break;
            }
        }
    }
    g_free(keys);
    g_free(values);
    return handled;
}

static gboolean tick(gpointer data) {
    (void)data;
    mikra_tick(app_state);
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
    if (!window && !create_window(app)) {
        startup_failed = 1;
        g_application_quit(G_APPLICATION(app));
        return;
    }
    if (gtk_widget_get_visible(GTK_WIDGET(window))) {
        sync_editor();
        ui_hide();
    } else {
        ui_show();
    }
}

int ui_run(void *state, unsigned width, unsigned rows, unsigned hotkey, unsigned modifiers) {
    (void)hotkey;
    (void)modifiers;
    app_state = state;
    window_width = width;
    row_count = rows;
    g_set_prgname("mikra");
    application = gtk_application_new("io.github.rudolf1517.Mikra", G_APPLICATION_DEFAULT_FLAGS);
    g_signal_connect(application, "activate", G_CALLBACK(activate), NULL);
    int result = g_application_run(G_APPLICATION(application), 0, NULL);
    if (timer) g_source_remove(timer);
    g_object_unref(application);
    return startup_failed ? startup_failed : result;
}
