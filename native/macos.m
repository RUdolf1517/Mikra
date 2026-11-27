#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#include "ui.h"

@interface MikraPanel : NSPanel
@end

@implementation MikraPanel
- (BOOL)canBecomeKeyWindow { return YES; }
- (BOOL)canBecomeMainWindow { return YES; }
@end

static void *app_state;
static MikraPanel *panel;
static NSTextField *field;
static NSTextField *status_label;
static NSTextField *hint_label;
static EventHotKeyRef live_hotkey;
static EventHotKeyRef reserved_hotkey;
static UInt32 live_hotkey_id = 1;
static NSMutableArray<NSTextField *> *labels;
static NSStackView *stack;
static BOOL updating;
static BOOL done;

static const struct { unsigned key; UInt32 physical; } key_map[] = {
    {'a', kVK_ANSI_A}, {'b', kVK_ANSI_B}, {'c', kVK_ANSI_C}, {'d', kVK_ANSI_D},
    {'e', kVK_ANSI_E}, {'f', kVK_ANSI_F}, {'g', kVK_ANSI_G}, {'h', kVK_ANSI_H},
    {'i', kVK_ANSI_I}, {'j', kVK_ANSI_J}, {'k', kVK_ANSI_K}, {'l', kVK_ANSI_L},
    {'m', kVK_ANSI_M}, {'n', kVK_ANSI_N}, {'o', kVK_ANSI_O}, {'p', kVK_ANSI_P},
    {'q', kVK_ANSI_Q}, {'r', kVK_ANSI_R}, {'s', kVK_ANSI_S}, {'t', kVK_ANSI_T},
    {'u', kVK_ANSI_U}, {'v', kVK_ANSI_V}, {'w', kVK_ANSI_W}, {'x', kVK_ANSI_X},
    {'y', kVK_ANSI_Y}, {'z', kVK_ANSI_Z},
    {'0', kVK_ANSI_0}, {'1', kVK_ANSI_1}, {'2', kVK_ANSI_2}, {'3', kVK_ANSI_3},
    {'4', kVK_ANSI_4}, {'5', kVK_ANSI_5}, {'6', kVK_ANSI_6}, {'7', kVK_ANSI_7},
    {'8', kVK_ANSI_8}, {'9', kVK_ANSI_9}, {' ', kVK_Space},
    {0xff52, kVK_UpArrow}, {0xff54, kVK_DownArrow}, {0xff51, kVK_LeftArrow},
    {0xff53, kVK_RightArrow}, {0xff09, kVK_Tab}, {0xff0d, kVK_Return},
    {0xff1b, kVK_Escape}, {0xff08, kVK_Delete}, {0xffff, kVK_ForwardDelete},
    {0xff50, kVK_Home}, {0xff57, kVK_End}, {0xff55, kVK_PageUp}, {0xff56, kVK_PageDown},
    {0xffbe, kVK_F1}, {0xffbf, kVK_F2}, {0xffc0, kVK_F3}, {0xffc1, kVK_F4},
    {0xffc2, kVK_F5}, {0xffc3, kVK_F6}, {0xffc4, kVK_F7}, {0xffc5, kVK_F8},
    {0xffc6, kVK_F9}, {0xffc7, kVK_F10}, {0xffc8, kVK_F11}, {0xffc9, kVK_F12},
};

static void sync_editor(void) {
    if (updating || !panel.isVisible) return;
    NSTextView *editor = (NSTextView *)field.currentEditor;
    if (!editor || editor.hasMarkedText) return;
    NSString *value = editor.string;
    NSRange range = editor.selectedRange;
    NSUInteger offset = range.location == NSNotFound ? value.length : MIN(range.location, value.length);
    const char *utf8 = value.UTF8String;
    if (!utf8 || strlen(utf8) != [value lengthOfBytesUsingEncoding:NSUTF8StringEncoding]) return;
    NSString *prefix = [value substringToIndex:offset];
    mikra_change(app_state, utf8, [prefix lengthOfBytesUsingEncoding:NSUTF8StringEncoding]);
}

static void fit_panel(void) {
    CGFloat height = ceil(stack.fittingSize.height) + 32;
    NSRect frame = panel.frame;
    frame.origin.y += (frame.size.height - height) / 2;
    frame.size.height = height;
    [panel setFrame:frame display:panel.isVisible];
}

void ui_rows(const char *const *items, size_t count, size_t selected) {
    for (NSUInteger i = 0; i < labels.count; i++) {
        NSTextField *label = labels[i];
        label.hidden = i >= count;
        if (i < count) {
            label.stringValue = [NSString stringWithFormat:@"%@  %@", i == selected ? @"›" : @" ",
                                  [NSString stringWithUTF8String:items[i]]];
            label.textColor = i == selected ? NSColor.controlAccentColor : NSColor.labelColor;
        }
    }
    fit_panel();
}

void ui_status(const char *text) {
    status_label.stringValue = [NSString stringWithUTF8String:text];
    status_label.hidden = !*text;
    fit_panel();
}

void ui_caption(const char *placeholder, const char *hint) {
    field.placeholderString = [NSString stringWithUTF8String:placeholder];
    hint_label.stringValue = [NSString stringWithUTF8String:hint];
    fit_panel();
}

void ui_select_text(void) {
    NSTextView *editor = (NSTextView *)field.currentEditor;
    editor.selectedRange = NSMakeRange(0, editor.string.length);
}

void ui_set_text(const char *text, size_t caret) {
    updating = YES;
    NSString *value = [NSString stringWithUTF8String:text];
    NSString *prefix = [[NSString alloc] initWithBytes:text length:caret encoding:NSUTF8StringEncoding];
    field.stringValue = value;
    NSTextView *editor = (NSTextView *)field.currentEditor;
    if (editor) {
        editor.string = value;
        editor.selectedRange = NSMakeRange(prefix.length, 0);
    }
    updating = NO;
}

static NSScreen *current_screen(void) {
    NSPoint mouse = NSEvent.mouseLocation;
    for (NSScreen *screen in NSScreen.screens) {
        if (NSPointInRect(mouse, screen.frame)) return screen;
    }
    return NSScreen.mainScreen;
}

void ui_width(unsigned width) {
    CGFloat max_width = NSWidth(current_screen().visibleFrame) - 32;
    CGFloat adjusted = max_width > 100 ? MIN(width, max_width) : width;
    NSRect frame = panel.frame;
    frame.origin.x += (frame.size.width - adjusted) / 2;
    frame.size.width = adjusted;
    [panel setFrame:frame display:panel.isVisible];
    fit_panel();
}


void ui_show(void) {
    if (panel.isVisible && panel.isKeyWindow) return;
    updating = YES;
    NSRect screen = current_screen().visibleFrame;
    [panel setFrameOrigin:NSMakePoint(NSMidX(screen) - NSWidth(panel.frame) / 2,
                                      NSMidY(screen) - NSHeight(panel.frame) / 2)];
    [panel makeKeyAndOrderFront:nil];
    [panel makeFirstResponder:field];
    NSTextView *editor = (NSTextView *)field.currentEditor;
    editor.selectedRange = NSMakeRange(editor.string.length, 0);
    updating = NO;
}

void ui_hide(void) {
    updating = YES;
    [panel orderOut:nil];
    updating = NO;
}

void ui_quit(void) {
    done = YES;
    ui_hide();
    [NSApp stop:nil];
    // stop: takes effect when the application receives the next event.
    [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint
        modifierFlags:0 timestamp:0 windowNumber:0 context:nil subtype:0 data1:0 data2:0] atStart:NO];
}

static OSStatus register_shortcut(unsigned key, unsigned modifiers, UInt32 identifier,
                                  EventHotKeyRef *reference) {
    UInt32 physical = UINT32_MAX;
    for (size_t i = 0; i < sizeof(key_map) / sizeof(key_map[0]); i++) {
        if (key_map[i].key == key) physical = key_map[i].physical;
    }
    UInt32 flags = (modifiers & 1 ? shiftKey : 0) | (modifiers & 2 ? controlKey : 0)
        | (modifiers & 4 ? optionKey : 0) | (modifiers & 8 ? cmdKey : 0);
    return RegisterEventHotKey(physical, flags, (EventHotKeyID){0x4d696b72, identifier},
                               GetApplicationEventTarget(), 0, reference);
}

int ui_reserve_hotkey(unsigned key, unsigned modifiers) {
    return (int)register_shortcut(key, modifiers, 3 - live_hotkey_id, &reserved_hotkey);
}

void ui_finish_hotkey(int commit) {
    if (!reserved_hotkey) return;
    if (commit) {
        UnregisterEventHotKey(live_hotkey);
        live_hotkey = reserved_hotkey;
        live_hotkey_id = 3 - live_hotkey_id;
    } else {
        UnregisterEventHotKey(reserved_hotkey);
    }
    reserved_hotkey = NULL;
}

static OSStatus hotkey_handler(EventHandlerCallRef next, EventRef event, void *context) {
    (void)next;
    (void)context;
    EventHotKeyID identifier;
    if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL,
                          sizeof(identifier), NULL, &identifier) != noErr ||
        identifier.signature != 0x4d696b72 || identifier.id != live_hotkey_id) return eventNotHandledErr;
    if (panel.isVisible && panel.isKeyWindow) {
        sync_editor();
        ui_hide();
    } else {
        ui_show();
    }
    return noErr;
}

static NSEvent *key_event(NSEvent *event) {
    if (updating || event.window != panel || !panel.isKeyWindow) return event;
    if ([(NSTextView *)field.currentEditor hasMarkedText]) return event;
    unsigned key = 0;
    if (event.keyCode == kVK_ANSI_KeypadEnter) key = 0xff0d;
    for (size_t i = 0; !key && i < sizeof(key_map) / sizeof(key_map[0]); i++) {
        if (event.keyCode == key_map[i].physical) key = key_map[i].key;
    }
    NSEventModifierFlags flags = event.modifierFlags;
    unsigned mods = !!(flags & NSEventModifierFlagShift) | (!!(flags & NSEventModifierFlagControl) << 1)
        | (!!(flags & NSEventModifierFlagOption) << 2) | (!!(flags & NSEventModifierFlagCommand) << 3);
    sync_editor();
    return key && mikra_key(app_state, key, mods) ? nil : event;
}

int ui_run(void *state, unsigned width, unsigned rows, unsigned hotkey, unsigned modifiers) {
    @autoreleasepool {
        app_state = state;
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        CGFloat screen_width = NSWidth(current_screen().visibleFrame);
        if (screen_width > 100) width = MIN(width, (unsigned)screen_width - 32);
        panel = [[MikraPanel alloc] initWithContentRect:NSMakeRect(0, 0, width, 80)
            styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
            backing:NSBackingStoreBuffered defer:NO];
        panel.title = @"Mikra";
        panel.level = NSFloatingWindowLevel;
        panel.opaque = NO;
        panel.backgroundColor = NSColor.clearColor;
        panel.hasShadow = YES;
        panel.hidesOnDeactivate = NO;
        panel.becomesKeyOnlyIfNeeded = NO;
        panel.collectionBehavior = NSWindowCollectionBehaviorMoveToActiveSpace
            | NSWindowCollectionBehaviorFullScreenAuxiliary;
        NSVisualEffectView *background = [[NSVisualEffectView alloc] initWithFrame:panel.contentView.bounds];
        background.material = NSVisualEffectMaterialHUDWindow;
        background.blendingMode = NSVisualEffectBlendingModeBehindWindow;
        background.wantsLayer = YES;
        background.layer.cornerRadius = 16;
        background.layer.masksToBounds = YES;
        panel.contentView = background;

        stack = [NSStackView new];
        stack.orientation = NSUserInterfaceLayoutOrientationVertical;
        stack.alignment = NSLayoutAttributeLeading;
        stack.spacing = 6;
        stack.translatesAutoresizingMaskIntoConstraints = NO;
        [background addSubview:stack];
        [NSLayoutConstraint activateConstraints:@[
            [stack.leadingAnchor constraintEqualToAnchor:background.leadingAnchor constant:16],
            [stack.trailingAnchor constraintEqualToAnchor:background.trailingAnchor constant:-16],
            [stack.topAnchor constraintEqualToAnchor:background.topAnchor constant:16],
        ]];
        field = [NSTextField textFieldWithString:@""];
        field.placeholderString = @"Type text to speak";
        field.font = [NSFont systemFontOfSize:19];
        field.usesSingleLineMode = YES;
        [field.cell setScrollable:YES];
        [stack addArrangedSubview:field];
        [field.widthAnchor constraintEqualToAnchor:stack.widthAnchor].active = YES;

        labels = [NSMutableArray arrayWithCapacity:rows];
        for (unsigned i = 0; i < rows; i++) {
            NSTextField *label = [NSTextField labelWithString:@""];
            label.font = [NSFont systemFontOfSize:15];
            label.lineBreakMode = NSLineBreakByTruncatingTail;
            [label setContentCompressionResistancePriority:NSLayoutPriorityDefaultLow
                                           forOrientation:NSLayoutConstraintOrientationHorizontal];
            [stack addArrangedSubview:label];
            [label.widthAnchor constraintLessThanOrEqualToAnchor:stack.widthAnchor].active = YES;
            label.hidden = YES;
            [labels addObject:label];
        }
        hint_label = [NSTextField wrappingLabelWithString:@""];
        hint_label.font = [NSFont systemFontOfSize:12];
        hint_label.textColor = NSColor.secondaryLabelColor;
        [stack addArrangedSubview:hint_label];
        [hint_label.widthAnchor constraintEqualToAnchor:stack.widthAnchor].active = YES;
        status_label = [NSTextField wrappingLabelWithString:@""];
        status_label.textColor = NSColor.secondaryLabelColor;
        [stack addArrangedSubview:status_label];
        [status_label.widthAnchor constraintEqualToAnchor:stack.widthAnchor].active = YES;
        status_label.hidden = YES;
        fit_panel();

        EventHandlerRef handler = NULL;
        EventTypeSpec type = {kEventClassKeyboard, kEventHotKeyReleased};
        OSStatus result = InstallApplicationEventHandler(hotkey_handler, 1, &type, NULL, &handler);
        if (result == noErr) result = register_shortcut(hotkey, modifiers, live_hotkey_id, &live_hotkey);
        if (result != noErr) {
            fprintf(stderr, "Mikra: could not register the global shortcut (%d). Choose a different hotkey.\n", (int)result);
            if (handler) RemoveEventHandler(handler);
            return 1;
        }
        id monitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskKeyDown handler:^NSEvent *(NSEvent *event) {
            return key_event(event);
        }];
        id change = [NSNotificationCenter.defaultCenter addObserverForName:NSControlTextDidChangeNotification
            object:field queue:nil usingBlock:^(__unused NSNotification *notification) { sync_editor(); }];
        NSTimer *timer = [NSTimer scheduledTimerWithTimeInterval:0.06 repeats:YES block:^(__unused NSTimer *active) {
            if (!done) {
                sync_editor();
                mikra_tick(app_state);
            }
        }];
        mikra_ready(app_state);
        [NSApp run];
        [timer invalidate];
        [NSNotificationCenter.defaultCenter removeObserver:change];
        [NSEvent removeMonitor:monitor];
        UnregisterEventHotKey(live_hotkey);
        RemoveEventHandler(handler);
        return 0;
    }
}
