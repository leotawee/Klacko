// thock — the keyboard-sound engine, embedded in the ThocKey app process.
//
// Everything here must be called on the main thread: thock_start/stop touch the
// main run loop and the event tap, and the render thread stays lock-free.
//
// State and preferences live in the domain io.github.vactuzx-dot.thock, written
// by the ThocKey menu bar app:
//   volume  0...1   output volume — re-read by thock_start, applied live by thock_set_volume
//   pack    string  folder name under <support>/thock/packs

#ifndef THOCK_H
#define THOCK_H

#include <stdbool.h>

// enum_extensibility(closed): imports into Swift as a real enum (ThockStatus.THOCK_OK, ...).
typedef enum __attribute__((enum_extensibility(closed))) : int {
    THOCK_OK = 0,
    THOCK_NO_AUDIO = 1,       // cannot open the audio output
    THOCK_NO_PERMISSION = 2,  // no Accessibility permission for the event tap
    THOCK_NO_PACK = 3,        // no usable sound pack
} ThockStatus;

// Starts the engine, restarting it first when it is already on (fresh pack, fresh prefs).
ThockStatus thock_start(void);

// Tears everything down: tap, run-loop source and timer, audio unit, loaded sounds.
void thock_stop(void);

// True between a successful thock_start and the matching thock_stop.
bool thock_running(void);

// Applies the volume at once (also write the preference if it should survive a restart).
void thock_set_volume(double volume);

// Plays every loaded sound once and reports "thock: played N/N sounds from <dir>".
// dir_or_NULL picks the preferred pack when NULL. Process must exit afterwards.
int thock_selftest(const char *dir_or_NULL);

#endif
