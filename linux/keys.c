// klacko-keys — the only privileged piece of Klacko (setgid `input`, mode 2755).
//
// Opens every /dev/input/event* that looks like a keyboard, read-only, never EVIOCGRAB (a
// grabbed helper would swallow keys from the user), and follows hotplug with inotify.
//
// It writes exactly one byte to stdout per key press: 0 for an ordinary key, else the index
// of a special sound (keys.h). It must never write key codes, device names or anything else,
// so a program running it cannot learn which letters were typed. Autorepeat (value 2) counts
// for non-modifier keys; releases are silent. Exits when its stdout reader goes away.
//
// Libc only: no configuration files, no environment variables, no arguments that change what
// it opens — every open below is hardcoded to /dev/input/event*.
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#include <sys/inotify.h>
#include <sys/ioctl.h>
#include <linux/input.h>
#include <unistd.h>
#include "keys.h"

#define MAX_DEVICES 64

static int devices[MAX_DEVICES];
static char device_names[MAX_DEVICES][NAME_MAX + 1]; // fd numbers get recycled; names identify devices
static int ndevices;

// A keyboard announces itself by having KEY_A (an alphabetic keyboard, not a mouse or
// power button). EVIOCGBIT is the only ioctl used, and only to look, never to grab.
static bool is_keyboard(int fd) {
    unsigned char bits[(KEY_A + 7) / 8];
    memset(bits, 0, sizeof bits);
    if (ioctl(fd, EVIOCGBIT(EV_KEY, sizeof bits), bits) < 0) return false;
    return bits[KEY_A / 8] & (1 << KEY_A % 8);
}

// Opens every event* in /dev/input that is a keyboard and not open yet.
static void scan(void) {
    DIR *dir = opendir("/dev/input");
    if (!dir) return;
    struct dirent *e;
    while ((e = readdir(dir)) && ndevices < MAX_DEVICES) {
        if (strncmp(e->d_name, "event", 5)) continue;
        bool known = false;
        for (int i = 0; i < ndevices; i++)
            if (!strcmp(device_names[i], e->d_name)) known = true;
        if (known) continue;
        char path[64 + NAME_MAX];
        snprintf(path, sizeof path, "/dev/input/%s", e->d_name);
        int fd = open(path, O_RDONLY);
        if (fd < 0) continue; // a device we cannot read is skipped silently
        if (!is_keyboard(fd)) { close(fd); continue; }
        devices[ndevices] = fd;
        snprintf(device_names[ndevices], sizeof device_names[ndevices], "%s", e->d_name);
        ndevices++;
    }
    closedir(dir);
}

// One byte per press. A failed write (reader gone: SIGPIPE ignored, so EPIPE) ends the helper.
static void emit(unsigned char byte) {
    if (write(STDOUT_FILENO, &byte, 1) != 1) _exit(0);
}

int main(int argc, char **argv) {
    (void)argc, (void)argv; // arguments are ignored by design: nothing may change what opens
    signal(SIGPIPE, SIG_IGN); // the reader's exit is a normal shutdown, not a crash

    int notify = inotify_init();
    // IN_ATTRIB too: udev sets the group only after the node appears, so the first open of a
    // fresh device fails and must be retried when the permissions land.
    if (notify < 0 || inotify_add_watch(notify, "/dev/input", IN_CREATE | IN_MOVED_TO | IN_ATTRIB) < 0)
        return 1;
    fcntl(notify, F_SETFL, O_NONBLOCK); // draining the queue below must not block

    scan();
    if (!ndevices) return 1; // no keyboard reachable: the caller must see the failure now

    struct pollfd fds[MAX_DEVICES + 1];
    for (;;) {
        int n = 0;
        fds[n++] = (struct pollfd){.fd = notify, .events = POLLIN};
        for (int i = 0; i < ndevices; i++)
            fds[n++] = (struct pollfd){.fd = devices[i], .events = POLLIN};

        if (poll(fds, n, -1) < 0) {
            if (errno == EINTR) continue;
            return 1;
        }
        if (fds[0].revents & POLLIN) { // new keyboard plugged in: drain and rescan
            char buf[4096];
            while (read(notify, buf, sizeof buf) > 0) {}
            scan();
        }
        for (int i = 1; i < n; i++) {
            if (!fds[i].revents) continue;
            struct input_event events[32];
            ssize_t got = read(fds[i].fd, events, sizeof events);
            if (got <= 0 && (got < 0 ? errno != EAGAIN && errno != EINTR : true)) {
                // Device unplugged (ENODEV) or otherwise gone: drop it; inotify brings the next one.
                for (int j = 0; j < ndevices; j++)
                    if (devices[j] == fds[i].fd) {
                        close(devices[j]);
                        devices[j] = -1;
                        device_names[j][0] = 0;
                    }
            } else if (got > 0) {
                for (size_t k = 0; k < (size_t)got / sizeof *events; k++) {
                    const struct input_event *ev = &events[k];
                    if (ev->type != EV_KEY) continue;
                    if (ev->code >= BTN_MISC) continue; // combo devices: mouse buttons never click
                    int index = key_index(ev->code);
                    if (ev->value == 1) emit((unsigned char)index);
                    else if (ev->value == 2) {
                        bool modifier = false;
                        for (unsigned s = 0; s < sizeof KEY_SPECIALS / sizeof *KEY_SPECIALS; s++)
                            if (KEY_SPECIALS[s].code == ev->code) modifier = KEY_SPECIALS[s].modifier;
                        if (!modifier) emit((unsigned char)index); // repeats of a held letter count
                    }
                }
            }
        }
        // Compact the dead slots so scan() can reuse them.
        int w = 0;
        for (int i = 0; i < ndevices; i++)
            if (devices[i] >= 0) {
                if (w != i) { // memcpy-sized move, never overlapping strcpy
                    devices[w] = devices[i];
                    memcpy(device_names[w], device_names[i], sizeof device_names[0]);
                }
                w++;
            }
        for (int i = w; i < ndevices; i++) device_names[i][0] = 0;
        ndevices = w;
    }
}
