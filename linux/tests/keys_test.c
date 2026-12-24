// The key-code -> sound-index protocol (keys.h) as both binaries see it: an ordinary letter
// must map to 0, every special key to its fixed index, and the names must match the WAV
// file names klacko loads ("shift.wav" for index 10 and so on).
#include <stdio.h>
#include <string.h>
#include "../keys.h"

static int failed;

static void check(int ok, const char *what) {
    if (!ok) {
        fprintf(stderr, "FAIL: %s\n", what);
        failed = 1;
    }
}

int main(void) {
    // Ordinary keys, including one past every special code, all yield 0.
    check(key_index(KEY_A) == 0, "KEY_A is ordinary");
    check(key_index(KEY_Q) == 0, "KEY_Q is ordinary");
    check(key_index(KEY_9) == 0, "KEY_9 is ordinary");
    check(key_index(KEY_F13) == 0, "KEY_F13 is ordinary");
    check(key_index(KEY_F24) == 0, "KEY_F24 is ordinary");

    // The fixed protocol order: 1 space, 2 return, 3 tab, 4 delete, 5 escape,
    // 6 left, 7 right, 8 up, 9 down, 10 shift, 11 control, 12 option, 13 command, 14 capslock.
    check(key_index(KEY_SPACE) == 1, "space is 1");
    check(key_index(KEY_ENTER) == 2, "return is 2");
    check(key_index(KEY_TAB) == 3, "tab is 3");
    check(key_index(KEY_BACKSPACE) == 4, "delete is 4");
    check(key_index(KEY_ESC) == 5, "escape is 5");
    check(key_index(KEY_LEFT) == 6, "left is 6");
    check(key_index(KEY_RIGHT) == 7, "right is 7");
    check(key_index(KEY_UP) == 8, "up is 8");
    check(key_index(KEY_DOWN) == 9, "down is 9");
    check(key_index(KEY_LEFTSHIFT) == 10 && key_index(KEY_RIGHTSHIFT) == 10, "both shifts are 10");
    check(key_index(KEY_LEFTCTRL) == 11 && key_index(KEY_RIGHTCTRL) == 11, "both controls are 11");
    check(key_index(KEY_LEFTALT) == 12 && key_index(KEY_RIGHTALT) == 12, "both alts are 12 (option)");
    check(key_index(KEY_LEFTMETA) == 13 && key_index(KEY_RIGHTMETA) == 13, "both metas are 13 (command)");
    check(key_index(KEY_CAPSLOCK) == 14, "capslock is 14");

    // Every index resolves to exactly one name, matching the WAV file names.
    static const char *const names[KEY_SPECIAL_COUNT] = {
        "space", "return", "tab", "delete", "escape", "left", "right", "up", "down",
        "shift", "control", "option", "command", "capslock",
    };
    for (int i = 1; i <= KEY_SPECIAL_COUNT; i++) {
        check(key_special_name(i) && !strcmp(key_special_name(i), names[i - 1]), "special has its file name");
        check(key_special_modifier(i) == (i >= 10), "10..14 are the modifiers");
    }
    check(!strcmp(key_special_name(12), "option"), "12 is named option");
    check(!strcmp(key_special_name(13), "command"), "13 is named command");
    check(!key_special_name(0) && !key_special_name(15), "0 and 15 have no name");

    if (failed) return 1;
    printf("keys_test: ok\n");
    return 0;
}
