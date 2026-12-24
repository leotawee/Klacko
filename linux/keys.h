// The protocol between klacko-keys and klacko: one byte per key press.
// 0 is an ordinary key; 1..14 are the special sounds, in this fixed order.
// Modifier keys stay silent unless a WAV named after them exists (klacko decides).
#ifndef KLACKO_KEYS_H
#define KLACKO_KEYS_H
#include <linux/input-event-codes.h>

#define KEY_SPECIAL_COUNT 14

// `modifier` is informational for klacko (no file = silence); codes are Linux key codes.
static const struct { unsigned short code; unsigned char index; const char *name; unsigned char modifier; } KEY_SPECIALS[] = {
    {KEY_SPACE, 1, "space", 0},    {KEY_ENTER, 2, "return", 0},   {KEY_TAB, 3, "tab", 0},
    {KEY_BACKSPACE, 4, "delete", 0}, {KEY_ESC, 5, "escape", 0},  {KEY_LEFT, 6, "left", 0},
    {KEY_RIGHT, 7, "right", 0},    {KEY_UP, 8, "up", 0},          {KEY_DOWN, 9, "down", 0},
    {KEY_LEFTSHIFT, 10, "shift", 1}, {KEY_RIGHTSHIFT, 10, "shift", 1},
    {KEY_LEFTCTRL, 11, "control", 1}, {KEY_RIGHTCTRL, 11, "control", 1},
    {KEY_LEFTALT, 12, "option", 1}, {KEY_RIGHTALT, 12, "option", 1},
    {KEY_LEFTMETA, 13, "command", 1}, {KEY_RIGHTMETA, 13, "command", 1},
    {KEY_CAPSLOCK, 14, "capslock", 1},
};

static inline int key_index(unsigned short code) {
    for (unsigned i = 0; i < sizeof KEY_SPECIALS / sizeof *KEY_SPECIALS; i++)
        if (KEY_SPECIALS[i].code == code) return KEY_SPECIALS[i].index;
    return 0;
}

// The file name ("space" -> space.wav) bound to a special index, or NULL. Shift, control,
// option and command each cover two codes, so the first entry with that index wins.
static inline const char *key_special_name(int index) {
    for (unsigned i = 0; i < sizeof KEY_SPECIALS / sizeof *KEY_SPECIALS; i++)
        if (KEY_SPECIALS[i].index == index) return KEY_SPECIALS[i].name;
    return NULL;
}

static inline int key_special_modifier(int index) {
    for (unsigned i = 0; i < sizeof KEY_SPECIALS / sizeof *KEY_SPECIALS; i++)
        if (KEY_SPECIALS[i].index == index) return KEY_SPECIALS[i].modifier;
    return 0;
}
#endif
