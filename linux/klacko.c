// klacko — system-wide keyboard sound for Linux, one unprivileged binary.
//
// `klacko run` is the engine: it spawns the setgid helper /usr/local/libexec/klacko-keys
// (which emits one byte per key press, see keys.h), mixes preloaded WAVs into the ALSA
// `default` device and reloads settings within about a second of a change. Every other
// subcommand drives the engine through a small settings file, never touching audio itself.
//
// Exit codes: 1 general failure, 2 usage, 3 no pack.
#define _GNU_SOURCE
#include <alsa/asoundlib.h>
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include "../src/wav.h"
#include "../src/update.h"
#include "keys.h"

#define VOICES 32
#define MAX_SOUNDS 32
#define OUT_RATE 44100
#define PERIOD 256   // ~6 ms of output buffering, like the macOS engine
#define IDLE_CLOSE 5 // seconds without a key press before the ALSA device is closed
#define HELPER "/usr/local/libexec/klacko-keys"
#define REPO "https://github.com/leotawee/Klacko"
// Monkeytype's GPL-3.0 repository, pinned to one commit (same as the macOS and Windows apps).
#define SOUNDS_URL "https://raw.githubusercontent.com/monkeytypegame/monkeytype/" \
                   "b03a2876651ae88743037329418e94128a29a317/frontend/static/sounds/click"
#define MAX_DOWNLOAD (64 << 20)

// The 20 "play sound on click" packs of monkeytype.com, the same list as the other apps.
static const struct { int id; const char *name; } online[] = {
    {1, "click"}, {2, "beep"}, {3, "pop"}, {4, "nk creams"}, {5, "typewriter"}, {6, "osu"},
    {7, "hitmarker"}, {14, "fist fight"}, {15, "rubber keys"}, {16, "fart"},
    {17, "akko lavenders"}, {18, "cherrymx black abs"}, {19, "cherrymx black pbt"},
    {20, "cherrymx blue abs"}, {21, "cherrymx blue pbt"}, {22, "cherrymx brown pbt"},
    {23, "kailih box white"}, {24, "razer green"}, {25, "tealios v2"}, {26, "trust gxt"},
};
#define ONLINE_COUNT (int)(sizeof online / sizeof *online)

typedef struct {
    char name[64]; // file name without .wav
    int index;     // 1..14 for a special key, else 0
    float *pcm;    // interleaved stereo
    size_t frames;
    unsigned rate;
} Sound;

static Sound sounds[MAX_SOUNDS];
static int nsounds, generic[MAX_SOUNDS], ngeneric;
static double volume = 40; // percent, 0..100
static char pack[256] = "";  // folder name of the selected pack

// ---- paths -----------------------------------------------------------------------

static const char *home(void) {
    const char *h = getenv("HOME");
    return h && *h ? h : "/tmp"; // HOME is always set in a user session
}

static char *path(char *out, size_t cap, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(out, cap, fmt, ap);
    va_end(ap);
    return out;
}

static void packs_dir(char *out, size_t cap) {
    path(out, cap, "%s/.local/share/klacko/packs", home());
}

static void settings_path(char *out, size_t cap) {
    path(out, cap, "%s/.config/klacko/settings", home());
}

static void state_dir(char *out, size_t cap) {
    path(out, cap, "%s/.local/state/klacko", home());
}

static void lock_path(char *out, size_t cap) {
    // A user-writable runtime dir; without XDG_RUNTIME_DIR a per-uid /tmp name avoids
    // one user's lock file colliding with (or being pre-planted to attack) another's.
    const char *xdg = getenv("XDG_RUNTIME_DIR");
    if (xdg && *xdg) path(out, cap, "%s/klacko.lock", xdg);
    else path(out, cap, "/tmp/klacko-%ld.lock", (long)getuid());
}

// mkdir -p for the parents of a file path.
static void mkdir_parents(const char *file) {
    char tmp[PATH_MAX];
    snprintf(tmp, sizeof tmp, "%s", file);
    for (char *c = tmp + 1; *c; c++)
        if (*c == '/') {
            *c = 0;
            mkdir(tmp, 0755);
            *c = '/';
        }
}

// mkdir -p for a directory path (mkdir_parents stops before the last component).
static void mkdir_dir(const char *dir) {
    char tmp[PATH_MAX];
    snprintf(tmp, sizeof tmp, "%s", dir);
    mkdir_parents(tmp);
    mkdir(tmp, 0755); // EEXIST is fine
}

// Recursive remove, used for abandoned ".part" folders and the update scratch directory.
static void rmtree(const char *dir) {
    DIR *d = opendir(dir);
    if (d) {
        struct dirent *e;
        char child[PATH_MAX];
        while ((e = readdir(d))) {
            if (!strcmp(e->d_name, ".") || !strcmp(e->d_name, "..")) continue;
            path(child, sizeof child, "%s/%s", dir, e->d_name);
            rmtree(child);
        }
        closedir(d);
    }
    remove(dir);
}

// ---- settings --------------------------------------------------------------------

// Lines "key=value". Returns a malloc'd value or NULL; caller frees.
static char *read_setting(const char *key) {
    char file[PATH_MAX];
    settings_path(file, sizeof file);
    FILE *f = fopen(file, "r");
    if (!f) return NULL;
    char line[256], *found = NULL;
    while (fgets(line, sizeof line, f)) {
        line[strcspn(line, "\r\n")] = 0;
        char *eq = strchr(line, '=');
        if (!eq) continue;
        *eq = 0;
        if (!strcmp(line, key)) {
            found = strdup(eq + 1);
            break;
        }
    }
    fclose(f);
    return found;
}

// Replaces one key in the settings file, keeping the other lines and the file's order.
static void set_setting(const char *key, const char *value) {
    char file[PATH_MAX], tmp[PATH_MAX + 16], line[256];
    settings_path(file, sizeof file);
    mkdir_parents(file);
    snprintf(tmp, sizeof tmp, "%s.new", file);
    FILE *in = fopen(file, "r"), *out = fopen(tmp, "w");
    bool written = false;
    if (in) {
        while (fgets(line, sizeof line, in)) {
            char trimmed[256];
            snprintf(trimmed, sizeof trimmed, "%s", line);
            trimmed[strcspn(trimmed, "\r\n")] = 0;
            char *eq = strchr(trimmed, '=');
            if (eq && !strncmp(trimmed, key, (size_t)(eq - trimmed)) && !key[eq - trimmed]) {
                if (!written) fprintf(out, "%s=%s\n", key, value);
                written = true;
            } else {
                fputs(line, out);
            }
        }
        fclose(in);
    }
    if (!written) fprintf(out, "%s=%s\n", key, value);
    fclose(out);
    rename(tmp, file);
}

// volume=40, pack=click3-nk-creams — everything optional, with defaults.
static void load_settings(void) {
    char *s;
    if ((s = read_setting("volume"))) {
        char *end;
        double v = strtod(s, &end);
        if (end != s && !*end) volume = v < 0 ? 0 : v > 100 ? 100 : v;
        free(s);
    }
    if ((s = read_setting("pack"))) {
        snprintf(pack, sizeof pack, "%s", s);
        free(s);
    }
}

// ---- sounds ----------------------------------------------------------------------

static bool is_dir(const char *path) {
    struct stat st;
    return stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

// Download scratch folders ("click3-pop.part", "click3-pop.old") are never packs.
static bool is_scratch(const char *name) {
    size_t len = strlen(name);
    return len > 5 && (!strcmp(name + len - 5, ".part") || !strcmp(name + len - 4, ".old"));
}

// Lowercase with '-' folded to ' ': "click4-nk-creams", "nk-creams" and "nk creams" all
// normalize to the same text.
static void norm_name(char *out, size_t cap, const char *s) {
    size_t i = 0;
    for (; i + 1 < cap && *s; s++)
        out[i++] = *s == '-' ? ' ' : (char)tolower((unsigned char)*s);
    out[i] = 0;
}

static int index_of_name(const char *name) {
    for (unsigned i = 0; i < sizeof KEY_SPECIALS / sizeof *KEY_SPECIALS; i++)
        if (!strcmp(KEY_SPECIALS[i].name, name)) return KEY_SPECIALS[i].index;
    return 0;
}

static void add_sound(const char *path, const char *file) {
    if (nsounds >= MAX_SOUNDS) return;
    size_t len = strlen(file);
    if (len < 5 || strcmp(file + len - 4, ".wav")) return;
    Sound *s = &sounds[nsounds];
    memset(s, 0, sizeof *s);
    snprintf(s->name, sizeof s->name, "%.*s", (int)(len - 4), file);
    s->index = index_of_name(s->name);
    if (wav_read(fopen(path, "rb"), &s->pcm, &s->frames, &s->rate)) {
        if (!s->index) generic[ngeneric++] = nsounds;
        nsounds++;
    } else {
        fprintf(stderr, "klacko: skipping %s: not a supported WAV\n", path);
    }
}

static void load_dir(const char *dir) {
    DIR *d = opendir(dir);
    if (!d) return;
    struct dirent *e;
    while ((e = readdir(d))) {
        char p[PATH_MAX];
        struct stat st;
        // stat, not d_type: a symlink to a WAV is a WAV.
        if (snprintf(p, sizeof p, "%s/%s", dir, e->d_name) < (int)sizeof p &&
            !stat(p, &st) && S_ISREG(st.st_mode))
            add_sound(p, e->d_name);
    }
    closedir(d);
}

// Frees every loaded sound; call only with no voice holding a pcm pointer.
static void free_sounds(void) {
    for (int i = 0; i < nsounds; i++) {
        free(sounds[i].pcm);
        memset(&sounds[i], 0, sizeof sounds[i]);
    }
    nsounds = ngeneric = 0;
}

// The preferred pack, else the first one alphabetically that has a usable generic sound.
static bool pick_pack(char *out, size_t cap) {
    char packs[PATH_MAX];
    packs_dir(packs, sizeof packs);
    DIR *d = opendir(packs);
    if (!d) return false;
    struct dirent *e;
    char best[256] = "";
    while ((e = readdir(d)))
        if (e->d_name[0] != '.' && !is_scratch(e->d_name) && (!best[0] || strcmp(e->d_name, best) < 0))
            snprintf(best, sizeof best, "%s", e->d_name);
    closedir(d);
    if (!best[0]) return false;
    snprintf(out, cap, "%s", best);
    return true;
}

// Loads the selected pack (falling back to the first one), like reload() on Windows.
static bool load_pack(void) {
    char packs[PATH_MAX], dir[PATH_MAX + 256 + 64];
    packs_dir(packs, sizeof packs);
    if (!pack[0]) pick_pack(pack, sizeof pack);
    snprintf(dir, sizeof dir, "%s/%s", packs, pack);
    free_sounds();
    load_dir(dir);
    // The chosen folder may be empty or gone: any pack with a generic sound will do.
    for (DIR *d = ngeneric ? NULL : opendir(packs); d; ) {
        struct dirent *e = readdir(d);
        if (!e) {
            closedir(d);
            break;
        }
        if (e->d_name[0] == '.' || is_scratch(e->d_name)) continue;
        snprintf(dir, sizeof dir, "%s/%s", packs, e->d_name);
        free_sounds();
        load_dir(dir);
        if (ngeneric) {
            snprintf(pack, sizeof pack, "%s", e->d_name);
            break;
        }
    }
    return ngeneric > 0;
}

// ---- processes -------------------------------------------------------------------

// Runs argv with stdout captured (stderr discarded). Returns the exit code, or -1 when the
// child could not start. Used for curl: an argv, never a shell.
static int run_out(char *const argv[], char *out, size_t cap) {
    int fds[2];
    if (pipe(fds)) return -1;
    pid_t pid = fork();
    if (pid < 0) {
        close(fds[0]), close(fds[1]);
        return -1;
    }
    if (!pid) {
        dup2(fds[1], 1);
        int null = open("/dev/null", O_WRONLY);
        dup2(null, 2);
        execvp(argv[0], argv);
        _exit(127);
    }
    close(fds[1]);
    if (out) {
        size_t got = 0;
        ssize_t n;
        while (got + 1 < cap && (n = read(fds[0], out + got, cap - 1 - got)) > 0) got += n;
        out[got] = 0;
    }
    close(fds[0]);
    int status = 0;
    waitpid(pid, &status, 0);
    return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

// Runs argv with this process's stdio. Returns the exit code, or -1 when exec failed.
static int run_fg(char *const argv[]) {
    pid_t pid = fork();
    if (pid < 0) return -1;
    if (!pid) {
        execvp(argv[0], argv);
        _exit(127);
    }
    int status = 0;
    waitpid(pid, &status, 0);
    return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

// Reads a whole file (capped) into a malloc'd buffer. NULL on any failure.
static uint8_t *slurp(const char *path, size_t *len) {
    *len = 0;
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    fseek(f, 0, SEEK_END);
    long size = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (size < 0 || size > MAX_DOWNLOAD) {
        fclose(f);
        return NULL;
    }
    uint8_t *buf = malloc(size + 1);
    if (!buf || fread(buf, 1, size, f) != (size_t)size) {
        free(buf);
        fclose(f);
        return NULL;
    }
    fclose(f);
    *len = size;
    return buf;
}

static bool write_file(const char *path, const void *data, size_t len, mode_t mode) {
    FILE *f = fopen(path, "wb");
    if (!f) return false;
    bool ok = fwrite(data, 1, len, f) == len;
    fclose(f);
    chmod(path, mode);
    if (!ok) remove(path);
    return ok;
}

// ---- audio -----------------------------------------------------------------------

typedef struct { const Sound *s; double pos; } Voice;

static Voice voices[VOICES];
static int32_t mix[PERIOD * 2];
static int16_t frames[PERIOD * 2];

static snd_pcm_t *audio_open(void) {
    snd_pcm_t *pcm;
    if (snd_pcm_open(&pcm, "default", SND_PCM_STREAM_PLAYBACK, 0) < 0) return NULL;
    snd_pcm_hw_params_t *hw;
    snd_pcm_hw_params_alloca(&hw);
    snd_pcm_uframes_t period = PERIOD, buffer = PERIOD * 4;
    unsigned rate = OUT_RATE;
    if (snd_pcm_hw_params_any(pcm, hw) < 0 ||
        snd_pcm_hw_params_set_access(pcm, hw, SND_PCM_ACCESS_RW_INTERLEAVED) < 0 ||
        snd_pcm_hw_params_set_format(pcm, hw, SND_PCM_FORMAT_S16_LE) < 0 ||
        snd_pcm_hw_params_set_channels(pcm, hw, 2) < 0 ||
        snd_pcm_hw_params_set_rate_near(pcm, hw, &rate, 0) < 0 ||
        snd_pcm_hw_params_set_period_size_near(pcm, hw, &period, 0) < 0 ||
        snd_pcm_hw_params_set_buffer_size_near(pcm, hw, &buffer) < 0 ||
        snd_pcm_hw_params(pcm, hw) < 0) {
        snd_pcm_close(pcm);
        return NULL;
    }
    snd_pcm_sw_params_t *sw;
    snd_pcm_sw_params_alloca(&sw);
    if (snd_pcm_sw_params_current(pcm, sw) >= 0) {
        snd_pcm_sw_params_set_avail_min(pcm, sw, PERIOD);
        snd_pcm_sw_params(pcm, sw);
    }
    return pcm;
}

static bool play_byte(unsigned char b) {
    // All voices busy: drop rather than queue up and lag behind the fingers.
    int v = 0;
    while (v < VOICES && voices[v].s) v++;
    if (v == VOICES) return false;

    const Sound *s = NULL;
    if (b) {
        for (int i = 0; i < nsounds && !s; i++)
            if (sounds[i].index == b) s = &sounds[i];
        // A modifier without its own file stays silent; an ordinary special falls back to the pool.
        if (!s && key_special_modifier(b)) return false;
    }
    if (!s) {
        if (!ngeneric) return false;
        s = &sounds[generic[rand() % ngeneric]];
    }
    voices[v].s = s;
    voices[v].pos = 0;
    return true;
}

// One period of mixing into `frames`; sums in int32 and clamps so 32 simultaneous
// full-scale sounds wrap instead of distorting into each other.
static void render_period(float gain) {
    memset(mix, 0, sizeof mix);
    for (int v = 0; v < VOICES; v++) {
        const Sound *s = voices[v].s;
        if (!s) continue;
        double pos = voices[v].pos;
        for (int f = 0; f < PERIOD && (size_t)pos < s->frames; f++, pos += (double)s->rate / OUT_RATE) {
            mix[2 * f] += (int32_t)(s->pcm[2 * (size_t)pos] * gain * 32767.0f);
            mix[2 * f + 1] += (int32_t)(s->pcm[2 * (size_t)pos + 1] * gain * 32767.0f);
        }
        voices[v].pos = pos;
        if ((size_t)pos >= s->frames) voices[v].s = NULL;
    }
    for (int i = 0; i < PERIOD * 2; i++)
        frames[i] = mix[i] > 32767 ? 32767 : mix[i] < -32768 ? -32768 : (int16_t)mix[i];
}

static int active_voices(void) {
    int n = 0;
    for (int v = 0; v < VOICES; v++) n += voices[v].s != NULL;
    return n;
}

// ---- the engine ------------------------------------------------------------------

static bool engine_running(void) {
    char file[PATH_MAX];
    lock_path(file, sizeof file);
    int fd = open(file, O_RDWR | O_CLOEXEC | O_NOFOLLOW);
    if (fd < 0) return false;
    bool running = flock(fd, LOCK_EX | LOCK_NB) != 0;
    if (!running) flock(fd, LOCK_UN);
    close(fd);
    return running;
}

// Opens the helper. Returns the read end, or -1 with a message on stderr.
static pid_t helper_pid; // so a stopped engine takes its helper down with it

// SIGTERM (from `klacko stop`): kill the helper, exit. Default disposition would leave the
// helper running with a dead stdout reader until its next key press.
static void engine_dies(int sig) {
    (void)sig;
    if (helper_pid > 0) kill(helper_pid, SIGTERM);
    _exit(0);
}

static int spawn_helper(void) {
    if (access(HELPER, X_OK)) {
        fprintf(stderr, "klacko: %s is missing — run `sudo make -C linux install`\n", HELPER);
        return -1;
    }
    int fds[2];
    if (pipe(fds)) return -1;
    pid_t pid = fork();
    if (pid < 0) {
        close(fds[0]), close(fds[1]);
        return -1;
    }
    if (!pid) {
        dup2(fds[1], 1);
        close(fds[0]);
        close(fds[1]);
        execl(HELPER, "klacko-keys", (char *)NULL);
        _exit(127);
    }
    close(fds[1]);
    fcntl(fds[0], F_SETFL, O_NONBLOCK);
    helper_pid = pid;
    // A helper that cannot read any keyboard exits at once: surface that as a clear error.
    usleep(300 * 1000);
    int status = 0;
    if (waitpid(pid, &status, WNOHANG) == pid) {
        fprintf(stderr, "klacko: %s exited at once — cannot read any keyboard\n", HELPER);
        close(fds[0]);
        return -1;
    }
    return fds[0];
}

static void engine_loop(int keyfd, snd_pcm_t *pcm, time_t last_press) {
    char file[PATH_MAX], packs[PATH_MAX];
    settings_path(file, sizeof file);
    packs_dir(packs, sizeof packs);
    // Second-granularity mtimes miss fast changes: compare nanoseconds and the inode.
    struct timespec settings_sig = {0, 0};
    ino_t settings_ino = 0;
    struct stat st;
    if (!stat(file, &st)) settings_sig = st.st_mtim, settings_ino = st.st_ino;
    int tail = 0; // silent periods still owed to the device after the last sound drains

    for (;;) {
        // Settings change within about a second: volume applies at once, a pack change
        // reloads the sounds, and enabled=0 stops the engine (that is what `off` does).
        if (!stat(file, &st) && (st.st_mtim.tv_sec != settings_sig.tv_sec ||
                                 st.st_mtim.tv_nsec != settings_sig.tv_nsec ||
                                 st.st_ino != settings_ino)) {
            settings_sig = st.st_mtim, settings_ino = st.st_ino;
            char *enabled = read_setting("enabled");
            bool on = !enabled || strcmp(enabled, "0");
            free(enabled);
            if (!on) break;
            char was_pack[sizeof pack];
            strcpy(was_pack, pack);
            load_settings();
            if (strcmp(was_pack, pack)) {
                for (int v = 0; v < VOICES; v++) voices[v].s = NULL; // park before the pcm goes
                if (!load_pack()) {
                    fprintf(stderr, "klacko: no usable sound pack in %s\n", packs);
                    break;
                }
            }
        }

        // Keys from the helper. EOF or hangup means the helper is gone: report and stop.
        struct pollfd p = {.fd = keyfd, .events = POLLIN};
        poll(&p, 1, active_voices() || tail ? 0 : 1000);
        if (p.revents & POLLIN) {
            unsigned char bytes[64];
            ssize_t n = read(keyfd, bytes, sizeof bytes);
            if (n == 0) {
                fprintf(stderr, "klacko: the keyboard helper went away\n");
                break;
            }
            for (ssize_t i = 0; i < n; i++)
                if (play_byte(bytes[i])) time(&last_press);
        }
        if (p.revents & (POLLHUP | POLLERR)) {
            fprintf(stderr, "klacko: the keyboard helper went away\n");
            break;
        }

        // Audio: one period per loop turn; the write blocks ~6 ms, which paces the loop.
        if (active_voices()) {
            if (!pcm) {
                pcm = audio_open();
                if (!pcm) {
                    fprintf(stderr, "klacko: cannot open the ALSA default device — sounds are silent\n");
                    sleep(1);
                    continue;
                }
            }
            render_period((float)volume / 100);
            int err = snd_pcm_writei(pcm, frames, PERIOD);
            if (err == -EPIPE) { // underrun after an idle gap: recover and play this period too
                snd_pcm_prepare(pcm);
                err = snd_pcm_writei(pcm, frames, PERIOD);
            }
            if (err < 0 && err != -ESTRPIPE) {
                snd_pcm_close(pcm); // device lost: reopened on the next press
                pcm = NULL;
            }
            tail = 4; // the ALSA buffer still holds 4 periods of the sound's tail
        } else if (pcm) {
            if (tail > 0) { // play the buffered tail out before dropping anything
                memset(frames, 0, sizeof frames);
                if (snd_pcm_writei(pcm, frames, PERIOD) == -EPIPE) snd_pcm_prepare(pcm);
                tail--;
            } else {
                snd_pcm_drop(pcm);
                snd_pcm_prepare(pcm);
                if (time(NULL) - last_press > IDLE_CLOSE) {
                    snd_pcm_close(pcm);
                    pcm = NULL;
                }
            }
        }
    }
}

static int engine_run(void) {
    char file[PATH_MAX];
    lock_path(file, sizeof file);
    mkdir_parents(file);
    int lockfd = open(file, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0600);
    if (lockfd < 0 || flock(lockfd, LOCK_EX | LOCK_NB)) {
        fprintf(stderr, "klacko: an engine is already running\n");
        return 1;
    }
    if (ftruncate(lockfd, 0)) {} // a shorter pid must never leave stale digits behind
    char pid[32];
    int plen = snprintf(pid, sizeof pid, "%ld", (long)getpid());
    if (write(lockfd, pid, plen) != plen) {}

    load_settings();
    char *enabled = read_setting("enabled");
    bool on = !enabled || strcmp(enabled, "0");
    free(enabled);
    if (!on) {
        fprintf(stderr, "klacko: sound is off — run `klacko on`\n");
        return 1;
    }
    if (!load_pack()) {
        fprintf(stderr, "klacko: no usable sound pack in ~/.local/share/klacko/packs — try `klacko download`\n");
        return 3;
    }

    int keyfd = spawn_helper();
    if (keyfd < 0) return 1;
    signal(SIGTERM, engine_dies);

    time_t now = time(NULL);
    engine_loop(keyfd, NULL, now);
    return 0;
}

// ---- engine control --------------------------------------------------------------

static int cmd_start(void) {
    if (engine_running()) {
        puts("klacko: already running");
        return 0;
    }
    char self[PATH_MAX], log[PATH_MAX], dir[PATH_MAX];
    ssize_t len = readlink("/proc/self/exe", self, sizeof self - 1);
    if (len < 0) {
        fprintf(stderr, "klacko: cannot locate the binary\n");
        return 1;
    }
    self[len] = 0;
    state_dir(dir, sizeof dir);
    mkdir_dir(dir);
    path(log, sizeof log, "%s/klacko.log", dir);
    pid_t pid = fork();
    if (pid < 0) return 1;
    if (!pid) {
        setsid();
        int null = open("/dev/null", O_RDONLY);
        dup2(null, 0);
        int out = open(log, O_WRONLY | O_CREAT | O_APPEND, 0600);
        dup2(out, 1);
        dup2(out, 2);
        execl(self, "klacko", "run", (char *)NULL);
        _exit(127);
    }
    // A failing engine (no pack, no helper, no keyboard) dies at once: say so now. The
    // engine itself waits ~300 ms for the helper, so give it well over that.
    for (int i = 0; i < 12; i++) {
        usleep(100 * 1000);
        if (waitpid(pid, NULL, WNOHANG) == pid) {
            fprintf(stderr, "klacko: failed to start — see %s\n", log);
            return 1;
        }
    }
    puts("klacko: started");
    return 0;
}

static int cmd_stop(void) {
    char file[PATH_MAX];
    lock_path(file, sizeof file);
    if (!engine_running()) {
        puts("klacko: not running");
        return 0;
    }
    int fd = open(file, O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
    char pid[32] = "";
    if (fd >= 0) {
        ssize_t n = read(fd, pid, sizeof pid - 1);
        if (n > 0) pid[n] = 0;
        close(fd);
    }
    // Only a plain pid in [2, PID_MAX] is trusted: stale digits, a negative or an
    // out-of-range value would otherwise make kill() signal the wrong target (-1 = all).
    long victim = 0;
    bool ok = pid[0] && !pid[strspn(pid, "0123456789")];
    for (char *c = pid; ok && *c; c++) victim = victim * 10 + (*c - '0');
    if (!ok || victim < 2 || victim > 4194304) {
        fprintf(stderr, "klacko: cannot stop: bad pid in %s — remove the file if it is stale\n", file);
        return 1;
    }
    kill((pid_t)victim, SIGTERM);
    for (int i = 0; i < 20 && engine_running(); i++) usleep(100 * 1000);
    puts("klacko: stopped");
    return 0;
}

// A count of the packs the GUI could offer (usable, not scratch folders).
static bool is_scratch(const char *name);
static bool pack_usable(const char *packs, const char *name);
static int usable_pack_count(const char *packs) {
    DIR *d = opendir(packs);
    if (!d) return 0;
    struct dirent *e;
    int n = 0;
    while ((e = readdir(d)))
        if (e->d_name[0] != '.' && !is_scratch(e->d_name) && pack_usable(packs, e->d_name)) n++;
    closedir(d);
    return n;
}

static int cmd_status(int argc, char **argv) {
    load_settings();
    char *s = read_setting("enabled");
    bool enabled = !s || strcmp(s, "0");
    free(s);
    char packs[PATH_MAX];
    packs_dir(packs, sizeof packs);
    if (argc > 2 && !strcmp(argv[2], "-m")) { // machine-readable, for the GUI
        char autostart[PATH_MAX];
        snprintf(autostart, sizeof autostart, "%s/.config/autostart/klacko.desktop", home());
        struct stat st;
        printf("enabled=%d\nrunning=%d\nvolume=%d\npack=%s\npacks=%d\nlogin=%d\n",
               enabled, engine_running(), (int)volume, pack, usable_pack_count(packs),
               stat(autostart, &st) == 0);
        return 0;
    }
    printf("klacko: %s, sound %s, volume %d, pack %s (%s)\n",
           engine_running() ? "running" : "not running", enabled ? "on" : "off", (int)volume,
           pack[0] ? pack : "(none)", is_dir(packs) ? "packs folder present" : "packs folder missing");
    return 0;
}

static int cmd_on(bool on) {
    set_setting("enabled", on ? "1" : "0");
    puts(on ? "klacko: on" : "klacko: off (the engine stops within a second)");
    if (on && !engine_running()) return cmd_start();
    return 0;
}

static int cmd_volume(int argc, char **argv) {
    if (argc == 3) {
        char *end;
        long v = strtol(argv[2], &end, 10);
        if (end == argv[2] || *end || v < 0 || v > 100) {
            fprintf(stderr, "klacko: volume must be 0-100\n");
            return 2;
        }
        char text[8];
        snprintf(text, sizeof text, "%ld", v);
        set_setting("volume", text);
        printf("klacko: volume %ld\n", v);
        return 0;
    }
    load_settings();
    printf("klacko: volume %d\n", (int)volume);
    return 0;
}

// ---- packs -----------------------------------------------------------------------

// "click4-nk-creams" reads as "nk creams"; other folders keep their name (as on the apps).
static void pack_title(const char *folder, char *out, size_t cap) {
    size_t len = strlen(folder);
    if (len >= cap) len = cap - 1;
    memcpy(out, folder, len), out[len] = 0;
    if (!strncmp(folder, "click", 5)) {
        size_t skip = 5;
        while (folder[skip] >= '0' && folder[skip] <= '9') skip++;
        if (skip > 5 && folder[skip] == '-') {
            size_t len = strlen(folder + skip + 1);
            if (len >= cap) len = cap - 1;
            memcpy(out, folder + skip + 1, len), out[len] = 0;
            for (char *c = out; *c; c++)
                if (*c == '-') *c = ' ';
        }
    }
}

static bool pack_usable(const char *packs, const char *name) {
    char dir[PATH_MAX + 64], check[PATH_MAX + 128];
    snprintf(dir, sizeof dir, "%s/%s", packs, name);
    if (!is_dir(dir)) return false;
    DIR *d = opendir(dir);
    if (!d) return false;
    struct dirent *e;
    bool usable = false;
    while ((e = readdir(d)) && !usable) {
        size_t len = strlen(e->d_name);
        if (len < 5 || strcmp(e->d_name + len - 4, ".wav")) continue;
        snprintf(check, sizeof check, "%s/%s", dir, e->d_name);
        struct stat st;
        usable = !stat(check, &st) && S_ISREG(st.st_mode);
    }
    closedir(d);
    return usable;
}

static int cmd_packs(void) {
    char packs[PATH_MAX];
    packs_dir(packs, sizeof packs);
    DIR *d = opendir(packs);
    if (!d) {
        printf("klacko: no packs installed yet — try `klacko download`\n");
        return 3;
    }
    load_settings();
    struct dirent *e;
    char names[64][256];
    int n = 0;
    while ((e = readdir(d)) && n < 64)
        if (e->d_name[0] != '.' && !is_scratch(e->d_name) && pack_usable(packs, e->d_name))
            snprintf(names[n++], sizeof names[0], "%s", e->d_name);
    closedir(d);
    // Folders carry the download order in their click<N> prefix; sort to keep it stable.
    for (int i = 0; i < n; i++)
        for (int j = i + 1; j < n; j++)
            if (strcmp(names[i], names[j]) > 0) {
                char t[256];
                strcpy(t, names[i]), strcpy(names[i], names[j]), strcpy(names[j], t);
            }
    if (!n) {
        printf("klacko: no packs installed yet — try `klacko download`\n");
        return 3;
    }
    for (int i = 0; i < n; i++) {
        char title[256];
        pack_title(names[i], title, sizeof title);
        printf("%s %-24s %s\n", !strcmp(names[i], pack) ? "*" : " ", names[i],
               strcmp(title, names[i]) ? title : "");
    }
    return 0;
}

static int cmd_pack(const char *want) {
    char packs[PATH_MAX];
    packs_dir(packs, sizeof packs);
    // Accept the folder name, the pretty title, or any hyphen/space variant of either.
    char want_norm[256];
    norm_name(want_norm, sizeof want_norm, want);
    DIR *d = opendir(packs);
    if (d) {
        struct dirent *e;
        char match[256] = "";
        while ((e = readdir(d)) && !match[0]) {
            if (e->d_name[0] == '.' || is_scratch(e->d_name)) continue;
            char folder_norm[256], title_norm[256], title[256];
            norm_name(folder_norm, sizeof folder_norm, e->d_name);
            pack_title(e->d_name, title, sizeof title);
            norm_name(title_norm, sizeof title_norm, title);
            if (!strcmp(folder_norm, want_norm) || !strcmp(title_norm, want_norm))
                snprintf(match, sizeof match, "%s", e->d_name);
        }
        closedir(d);
        if (match[0]) want = match;
    }
    if (!pack_usable(packs, want)) {
        fprintf(stderr, "klacko: no pack called %s in %s\n", want, packs);
        return 1;
    }
    set_setting("pack", want);
    printf("klacko: pack %s\n", want);
    return 0;
}

static int cmd_folder(void) {
    char packs[PATH_MAX];
    packs_dir(packs, sizeof packs);
    puts(packs);
    return 0;
}

// ---- pack download ---------------------------------------------------------------

static int cmd_download(const char *want) {
    char packs[PATH_MAX];
    packs_dir(packs, sizeof packs);
    mkdir_dir(packs);

    if (want && !strcmp(want, "--list")) { // machine-readable for the GUI: folder<TAB>title
        for (int i = 0; i < ONLINE_COUNT; i++) {
            char folder[64], title[64];
            snprintf(folder, sizeof folder, "click%d-%s", online[i].id, online[i].name);
            for (char *c = folder; *c; c++)
                if (*c == ' ') *c = '-';
            pack_title(folder, title, sizeof title);
            printf("%s\t%s\n", folder, title);
        }
        return 0;
    }

    if (!want) { // list what is available
        puts("klacko: Monkeytype sound packs — `klacko download <name>` installs one:");
        for (int i = 0; i < ONLINE_COUNT; i++) {
            char folder[64];
            snprintf(folder, sizeof folder, "click%d-", online[i].id);
            snprintf(folder + strlen(folder), sizeof folder - strlen(folder), "%s", online[i].name);
            for (char *c = folder; *c; c++)
                if (*c == ' ') *c = '-';
            printf("  %-24s (%s)\n", folder, online[i].name);
        }
        return 0;
    }

    int id = -1;
    const char *name = NULL;
    char want_norm[256];
    norm_name(want_norm, sizeof want_norm, want);
    for (int i = 0; i < ONLINE_COUNT && id < 0; i++) {
        char folder[64];
        snprintf(folder, sizeof folder, "click%d-%s", online[i].id, online[i].name);
        for (char *c = folder; *c; c++)
            if (*c == ' ') *c = '-';
        char folder_norm[64], title_norm[64];
        norm_name(folder_norm, sizeof folder_norm, folder);
        norm_name(title_norm, sizeof title_norm, online[i].name);
        if (!strcmp(folder_norm, want_norm) || !strcmp(title_norm, want_norm))
            id = online[i].id, name = online[i].name;
    }
    if (id < 0) {
        fprintf(stderr, "klacko: no online pack called %s — run `klacko download` for the list\n", want);
        return 1;
    }

    char folder[64], part[PATH_MAX + 80], file[PATH_MAX + 96], url[512];
    snprintf(folder, sizeof folder, "click%d-", id);
    snprintf(folder + strlen(folder), sizeof folder - strlen(folder), "%s", name);
    for (char *c = folder; *c; c++)
        if (*c == ' ') *c = '-';
    path(part, sizeof part, "%s/%s.part", packs, folder);
    rmtree(part);
    mkdir_parents(part); // the packs folder itself
    mkdir(part, 0755);   // the scratch folder for this download, renamed into place at the end
    strcat(part, "/");

    // All or nothing: files land in "<folder>.part/" until a 404 ends the pack. curl's exit
    // code 22 means an HTTP error; 404 is the expected end, anything else is a failure.
    int count = 0;
    bool ended = false, failed = false;
    for (int n = 1; n <= MAX_SOUNDS && !ended && !failed; n++) {
        char wav[16];
        snprintf(wav, sizeof wav, "%d.wav", n);
        path(file, sizeof file, "%s%s", part, wav);
        snprintf(url, sizeof url, "%s%d/%d.wav", SOUNDS_URL, id, n);
        char *argv[] = {"curl", "-fsS", "--max-time", "30", "-o", file, url, NULL};
        int rc = run_out(argv, NULL, 0);
        if (rc == 22) ended = true;
        else if (rc != 0) failed = true;
        else {
            size_t len;
            uint8_t *wav_bytes = slurp(file, &len);
            if (wav_bytes && len >= 44 && !memcmp(wav_bytes, "RIFF", 4)) count++;
            else failed = true;
            free(wav_bytes);
        }
    }
    if (!ended || !count || failed) {
        fprintf(stderr, "klacko: download of %s failed (got %d sounds) — nothing was kept\n", folder, count);
        rmtree(part);
        return 1;
    }

    // The licence travels with the sounds, as on the other apps.
    path(file, sizeof file, "%sSOURCE.txt", part);
    FILE *f = fopen(file, "w");
    if (f) {
        fprintf(f, "Source: https://raw.githubusercontent.com/monkeytypegame/monkeytype/"
                   "b03a2876651ae88743037329418e94128a29a317/frontend/static/sounds/click%d/ - Monkeytype \"%s\"\n"
                   "Licence: GPL-3.0 - https://github.com/monkeytypegame/monkeytype\n",
                id, name);
        fclose(f);
    }
    char done[PATH_MAX + 64], old[PATH_MAX + 80];
    path(done, sizeof done, "%s/%s", packs, folder);
    if (is_dir(done)) { // replace an existing pack atomically: old aside, new in, old away
        path(old, sizeof old, "%s.old", done);
        rmtree(old);
        rename(done, old);
    }
    if (rename(part, done)) {
        fprintf(stderr, "klacko: cannot move the pack into place at %s\n", done);
        return 1;
    }
    rmtree(old);
    set_setting("pack", folder);
    printf("klacko: downloaded %d sounds from \"%s\" (%s) — pack selected\n", count, name, folder);
    return 0;
}

// ---- login -----------------------------------------------------------------------

static int cmd_login(bool on) {
    char file[PATH_MAX], self[PATH_MAX];
    path(file, sizeof file, "%s/.config/autostart/klacko.desktop", home());
    mkdir_parents(file);
    if (on) {
        // ~/.local/bin is often not on the session PATH: write the absolute Exec.
        ssize_t len = readlink("/proc/self/exe", self, sizeof self - 1);
        if (len < 0) {
            fprintf(stderr, "klacko: cannot locate the binary\n");
            return 1;
        }
        self[len] = 0;
        char desktop[PATH_MAX + 256];
        snprintf(desktop, sizeof desktop,
                 "[Desktop Entry]\n"
                 "Type=Application\n"
                 "Name=Klacko\n"
                 "Comment=Keyboard sounds\n"
                 "Exec=%s start\n"
                 "Terminal=false\n"
                 "X-GNOME-Autostart-enabled=true\n",
                 self);
        if (!write_file(file, desktop, strlen(desktop), 0644)) {
            fprintf(stderr, "klacko: cannot write %s\n", file);
            return 1;
        }
    } else if (unlink(file) && errno != ENOENT) {
        fprintf(stderr, "klacko: cannot remove %s\n", file);
        return 1;
    }
    puts(on ? "klacko: autostart on" : "klacko: autostart off");
    return 0;
}

// ---- selftest --------------------------------------------------------------------

// -t: play every sound of the current pack once, exit 0 when all of them finished.
static int cmd_selftest(void) {
    load_settings();
    if (!load_pack()) {
        fprintf(stderr, "klacko: no usable sound pack in ~/.local/share/klacko/packs — try `klacko download`\n");
        return 3;
    }
    snd_pcm_t *pcm = audio_open();
    if (!pcm) {
        fprintf(stderr, "klacko: cannot open the ALSA default device\n");
        return 1;
    }
    int played = 0;
    for (int i = 0; i < nsounds; i++) {
        voices[0].s = &sounds[i];
        voices[0].pos = 0;
        bool started = true;
        while (voices[0].s) {
            render_period((float)volume / 100);
            int err = snd_pcm_writei(pcm, frames, PERIOD);
            if (err == -EPIPE) snd_pcm_prepare(pcm);
            else if (err < 0) { started = false; break; }
        }
        played += started;
    }
    printf("klacko: played %d/%d sounds from ~/.local/share/klacko/packs/%s\n", played, nsounds, pack);
    snd_pcm_close(pcm);
    return played == nsounds ? 0 : 1;
}

// ---- update ----------------------------------------------------------------------

static int usage(void);

static int cmd_update(int argc, char **argv) {
    bool check_only = false, yes = false;
    for (int i = 2; i < argc; i++) {
        if (!strcmp(argv[i], "--check")) check_only = true;
        else if (!strcmp(argv[i], "--yes")) yes = true;
        else return usage();
    }
    // releases/latest redirects to .../releases/tag/v<version>: follow it and read the URL.
    char target[1024] = "";
    char *latest[] = {"curl", "-fsSL", "--max-time", "30", "-o", "/dev/null",
                      "-w", "%{url_effective}", REPO "/releases/latest", NULL};
    if (run_out(latest, target, sizeof target) || !strstr(target, "/releases/tag/")) {
        fprintf(stderr, "klacko: cannot reach %s/releases/latest\n", REPO);
        return 1;
    }
    char *tag = strstr(target, "/releases/tag/") + 14, *end = strchr(tag, '/');
    if (end) *end = 0;
    const char *candidate = *tag == 'v' ? tag + 1 : tag;
    if (!version_newer(candidate, VERSION)) {
        printf("klacko: %s is up to date (latest release: %s)\n", VERSION, candidate);
        return 0;
    }
    if (check_only) { // the GUI asks "is there something newer" without applying it
        printf("newest=%s\n", version_newer(candidate, VERSION) ? candidate : "");
        return 0;
    }
    if (!yes) {
        printf("klacko: update to %s? [y/N] ", candidate);
        fflush(stdout);
        char answer[16] = "";
        if (!fgets(answer, sizeof answer, stdin) || (answer[0] != 'y' && answer[0] != 'Y')) {
            puts("klacko: update cancelled");
            return 0;
        }
    }

    struct utsname sys;
    uname(&sys);
    const char *arch = !strcmp(sys.machine, "x86_64") || !strcmp(sys.machine, "amd64") ? "x86_64"
                       : !strcmp(sys.machine, "aarch64") || !strcmp(sys.machine, "arm64") ? "aarch64"
                       : NULL;
    if (!arch) {
        fprintf(stderr, "klacko: no release for %s\n", sys.machine);
        return 1;
    }
    char dir[PATH_MAX], tar[PATH_MAX], sig[PATH_MAX], url[512];
    state_dir(dir, sizeof dir);
    mkdir_dir(dir);
    path(tar, sizeof tar, "%s/update.tar.gz", dir);
    path(sig, sizeof sig, "%s/update.tar.gz.sig", dir);
    snprintf(url, sizeof url, "%s/releases/download/v%s/Klacko-%s-linux-%s.tar.gz",
             REPO, candidate, candidate, arch);
    char url_sig[sizeof url + 8];
    snprintf(url_sig, sizeof url_sig, "%s.sig", url);
    char *argv1[] = {"curl", "-fsSL", "--max-time", "300", "-o", tar, url, NULL};
    char *argv2[] = {"curl", "-fsSL", "--max-time", "60", "-o", sig, url_sig, NULL};
    if (run_out(argv1, NULL, 0) || run_out(argv2, NULL, 0)) {
        fprintf(stderr, "klacko: download of %s failed\n", candidate);
        return 1;
    }

    size_t tlen, slen;
    uint8_t *tdata = slurp(tar, &tlen), *sdata = slurp(sig, &slen);
    bool signed_ok = tdata && sdata && update_signed(tdata, tlen, sdata, slen);
    free(sdata);
    if (!signed_ok) {
        fprintf(stderr, "klacko: the update failed its signature check — nothing was changed\n");
        free(tdata);
        remove(tar), remove(sig);
        return 1;
    }

    char scratch[PATH_MAX], template[PATH_MAX];
    path(template, sizeof template, "%s/update-XXXXXX", dir);
    if (!mkdtemp(template)) {
        fprintf(stderr, "klacko: cannot create a scratch folder\n");
        free(tdata);
        return 1;
    }
    snprintf(scratch, sizeof scratch, "%s", template);
    char *untar[] = {"tar", "-xzf", tar, "-C", scratch, NULL};
    if (run_out(untar, NULL, 0)) {
        fprintf(stderr, "klacko: the downloaded archive is broken\n");
        rmtree(scratch);
        free(tdata);
        return 1;
    }

    // Replay protection, like the macOS app: the archive may be legitimately signed but
    // old (a stolen tag). Only proceed when the extracted binary is really newer.
    char newbin[PATH_MAX];
    path(newbin, sizeof newbin, "%s/klacko", scratch);
    char reported[64] = "";
    char *askver[] = {newbin, "version", NULL};
    if (run_out(askver, reported, sizeof reported)) {
        fprintf(stderr, "klacko: the archive's klacko binary does not run\n");
        rmtree(scratch);
        free(tdata);
        return 1;
    }
    reported[strcspn(reported, "\r\n")] = 0;
    if (!version_newer(reported, VERSION)) {
        fprintf(stderr, "klacko: the signed archive contains %s, not newer than this %s — nothing was changed\n",
                reported[0] ? reported : "(unknown)", VERSION);
        rmtree(scratch);
        free(tdata);
        return 1;
    }

    char self[PATH_MAX], staging[PATH_MAX];
    ssize_t sl = readlink("/proc/self/exe", self, sizeof self - 1);
    if (sl < 0) {
        fprintf(stderr, "klacko: cannot locate the running binary\n");
        rmtree(scratch);
        free(tdata);
        return 1;
    }
    self[sl] = 0;
    size_t nlen;
    uint8_t *nbin = slurp(newbin, &nlen);
    if (!nbin) {
        fprintf(stderr, "klacko: the archive has no klacko binary\n");
        rmtree(scratch);
        free(tdata);
        return 1;
    }
    // Replace next to the running binary and rename over it: an atomic cutover.
    char *slash = strrchr(self, '/');
    snprintf(staging, sizeof staging, "%.*s/.klacko.new.%ld", (int)(slash - self), self, (long)getpid());
    if (!write_file(staging, nbin, nlen, 0755) || rename(staging, self)) {
        fprintf(stderr, "klacko: cannot replace %s\n", self);
        free(nbin), free(tdata);
        rmtree(scratch);
        return 1;
    }
    free(nbin), free(tdata);

    // A GUI install updates itself too, when the tarball carries it (CLI installs stay CLI).
    char newgui[PATH_MAX], mygui[PATH_MAX];
    path(newgui, sizeof newgui, "%s/klacko-gui", scratch);
    char *slash2 = strrchr(self, '/');
    snprintf(mygui, sizeof mygui, "%.*s/klacko-gui", (int)(slash2 - self), self);
    size_t glen = 0, mylen = 0;
    uint8_t *gdata = slurp(newgui, &glen), *mydata = slurp(mygui, &mylen);
    if (gdata && mydata) { // only when a gui is already installed here
        char staging2[PATH_MAX];
        snprintf(staging2, sizeof staging2, "%.*s/.klacko-gui.new.%ld", (int)(slash2 - self), self, (long)getpid());
        if (write_file(staging2, gdata, glen, 0755) && rename(staging2, mygui))
            printf("klacko: the GUI was updated too\n");
    }
    free(gdata), free(mydata);

    // The helper needs root to install. A terminal gets sudo; without one (the GUI, an
    // autostart) pkexec asks for the password and reports cancel or failure.
    char newkeys[PATH_MAX];
    path(newkeys, sizeof newkeys, "%s/klacko-keys", scratch);
    size_t nlen2, hlen;
    uint8_t *nkeys = slurp(newkeys, &nlen2), *hkeys = slurp(HELPER, &hlen);
    if (nkeys && (!hkeys || nlen2 != hlen || memcmp(nkeys, hkeys, nlen2))) {
        bool tty = isatty(0);
        char *inst[] = {tty ? "sudo" : "pkexec", "install", "-o", "root", "-g", "input",
                        "-m", "2755", newkeys, HELPER, NULL};
        printf("klacko: the keyboard helper changed — installing it needs your %s:\n", tty ? "password" : "approval");
        int rc = run_fg(inst);
        if (rc == 127) fprintf(stderr, "klacko: neither sudo nor pkexec is available — install the helper by hand:\n"
                                       "  sudo install -o root -g input -m 2755 %s %s\n", newkeys, HELPER);
        else if (rc != 0) fprintf(stderr, "klacko: the helper install was cancelled or failed (%d) — the new helper is at %s\n", rc, newkeys);
    } else if (!nkeys) {
        fprintf(stderr, "klacko: note — the archive has no klacko-keys, the helper was left unchanged\n");
    }
    free(nkeys), free(hkeys);

    rmtree(scratch);
    remove(tar), remove(sig);
    printf("klacko: updated to %s — restart with `klacko stop && klacko start` if it is running\n", candidate);
    return 0;
}

// ---- main ------------------------------------------------------------------------

static int usage(void) {
    fprintf(stderr,
            "usage: klacko <command>\n"
            "  run             play sounds in the foreground\n"
            "  start | stop    run the engine in the background / stop it\n"
            "  on | off        enable or disable the sound (on also starts the engine)\n"
            "  status          what the engine is doing\n"
            "  volume [0-100]  show or set the volume\n"
            "  packs           list the installed packs\n"
            "  pack <name>     select a pack\n"
            "  download [name] list or install a Monkeytype sound pack\n"
            "  folder          print the packs folder\n"
            "  login on|off    start klacko at desktop login\n"
            "  update          check " REPO " for a newer version\n"
            "  -t              play every sound of the current pack\n"
            "  about | version\n");
    return 2;
}

int main(int argc, char **argv) {
    srand((unsigned)(getpid() ^ time(NULL)));
    if (argc < 2) return usage();
    const char *cmd = argv[1];

    if (!strcmp(cmd, "run")) return engine_run();
    if (!strcmp(cmd, "start")) return cmd_start();
    if (!strcmp(cmd, "stop")) return cmd_stop();
    if (!strcmp(cmd, "on")) return cmd_on(true);
    if (!strcmp(cmd, "off")) return cmd_on(false);
    if (!strcmp(cmd, "status")) return cmd_status(argc, argv);
    if (!strcmp(cmd, "volume")) return cmd_volume(argc, argv);
    if (!strcmp(cmd, "packs")) return cmd_packs();
    if (!strcmp(cmd, "pack")) {
        if (argc < 3) return usage();
        char want[256] = "";
        for (int i = 2; i < argc; i++) // `klacko pack nk creams` without the quotes
            snprintf(want + strlen(want), sizeof want - strlen(want), "%s%s", i > 2 ? " " : "", argv[i]);
        return cmd_pack(want);
    }
    if (!strcmp(cmd, "download")) {
        if (argc < 3) return cmd_download(NULL);
        char want[256] = "";
        for (int i = 2; i < argc; i++)
            snprintf(want + strlen(want), sizeof want - strlen(want), "%s%s", i > 2 ? " " : "", argv[i]);
        return cmd_download(want);
    }
    if (!strcmp(cmd, "folder")) return cmd_folder();
    if (!strcmp(cmd, "login")) {
        if (argc != 3 || (strcmp(argv[2], "on") && strcmp(argv[2], "off"))) return usage();
        return cmd_login(!strcmp(argv[2], "on"));
    }
    if (!strcmp(cmd, "update")) return cmd_update(argc, argv);
    if (!strcmp(cmd, "-t")) return cmd_selftest();
    if (!strcmp(cmd, "about"))
        printf("Klacko %s — keyboard sounds for Linux\nmade by leotawee — %s\n", VERSION, REPO);
    else if (!strcmp(cmd, "version")) puts(VERSION);
    else return usage();
    return 0;
}
