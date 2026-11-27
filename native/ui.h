#ifndef MIKRA_UI_H
#define MIKRA_UI_H

#include <stddef.h>
#include <stdint.h>

int ui_run(void *state, unsigned width, unsigned rows, unsigned hotkey, unsigned modifiers);
void ui_rows(const char *const *items, size_t count, size_t selected);
void ui_status(const char *text);
void ui_caption(const char *placeholder, const char *hint);
void ui_select_text(void);
void ui_width(unsigned width);
int ui_reserve_hotkey(unsigned key, unsigned modifiers);
void ui_finish_hotkey(int commit);
void ui_set_text(const char *text, size_t caret);
void ui_show(void);
void ui_hide(void);
void ui_quit(void);

void mikra_ready(void *state);
void mikra_change(void *state, const char *text, size_t caret);
int mikra_key(void *state, unsigned key, unsigned modifiers);
void mikra_tick(void *state);

#endif
