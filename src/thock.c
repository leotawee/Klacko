// thock — system-wide keyboard sound for macOS. Daemon half of Thock.app.
//
// Listens to key-down events (listen-only tap: never modifies, logs or stores
// them) and plays a preloaded WAV through AudioQueue. Every sound owns a pool
// of POOL buffers, so a key press does no allocation and no file I/O.
//
// Settings live in the preferences domain io.github.vactuzx-dot.thock, written
// by the Thock menu bar app:
//   volume  0...1   output volume — re-read on SIGHUP
//   pack    string  folder name under <support>/thock/packs
//
// Usage: thock [-t] [-v 0..1] [sounddir]
//   -t        self-test: play every loaded sound once, report, exit
//   -v / dir  override the preferences (testing only)
//
// Sound file names: a special key name ("space", "return", ...) binds that
// file to the key; every other file joins the generic pool used for all
// remaining keys (one is picked at random per press, like Monkeytype).

#define _DARWIN_C_SOURCE
#include <ApplicationServices/ApplicationServices.h>
#include <AudioToolbox/AudioToolbox.h>
#include <CoreFoundation/CoreFoundation.h>
#include <dispatch/dispatch.h>
#include <dirent.h>
#include <math.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

#define PREFS CFSTR("io.github.vactuzx-dot.thock")
#define POOL 8
#define MAX_SOUNDS 32

typedef struct {
    char *name;
    bool special;
    AudioQueueRef queue;
    AudioQueueBufferRef buf[POOL];
    bool busy[POOL];
} Sound;

typedef struct { Sound *s; int i; } Slot;

static Sound sounds[MAX_SOUNDS];
static int nsounds;
static Sound *generic[MAX_SOUNDS];
static int ngeneric;
static Slot slots[MAX_SOUNDS][POOL];
static double volume = NAN; // NAN until the preferences (or -v) set it
static CFMachPortRef tap;

static const struct { int code; const char *name; } specials[] = {
    {36, "return"}, {48, "tab"},     {49, "space"},    {51, "delete"},
    {53, "escape"}, {55, "command"}, {54, "command"},  {56, "shift"},
    {60, "shift"},  {57, "capslock"}, {58, "option"},  {61, "option"},
    {59, "control"}, {62, "control"}, {63, "fn"},
    {123, "left"},  {124, "right"},  {125, "down"},    {126, "up"},
};

// ---- preferences ----------------------------------------------------------------

static bool is_dir(const char *path) {
    struct stat st;
    return stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

static double pref_volume(void) {
    CFNumberRef n = CFPreferencesCopyAppValue(CFSTR("volume"), PREFS);
    double v = 0.4;
    if (n) CFNumberGetValue(n, kCFNumberDoubleType, &v), CFRelease(n);
    return v < 0 ? 0 : v > 1 ? 1 : v;
}

static void set_volume(double v) {
    for (int i = 0; i < nsounds; i++) AudioQueueSetParameter(sounds[i].queue, kAudioQueueParam_Volume, v);
}

// The pack folder: the preferred one, else the first one alphabetically.
static bool default_dir(char *out, size_t cap, const char *packs) {
    CFStringRef pref = CFPreferencesCopyAppValue(CFSTR("pack"), PREFS);
    if (pref) {
        char name[256] = "";
        bool ok = CFStringGetCString(pref, name, sizeof name, kCFStringEncodingUTF8);
        CFRelease(pref);
        if (ok && snprintf(out, cap, "%s/%s", packs, name) < (int)cap && is_dir(out)) return true;
    }
    DIR *d = opendir(packs);
    if (!d) return false;
    struct dirent *e;
    bool found = false;
    char best[256] = "";
    while ((e = readdir(d)))
        if (e->d_name[0] != '.' && (!found || strcmp(e->d_name, best) < 0)) {
            char path[PATH_MAX];
            if (snprintf(path, sizeof path, "%s/%s", packs, e->d_name) < (int)sizeof path && is_dir(path))
                strcpy(best, e->d_name), found = true;
        }
    closedir(d);
    return found && snprintf(out, cap, "%s/%s", packs, best) < (int)cap;
}

// ---- audio ----------------------------------------------------------------------

static unsigned le16(const unsigned char *p) { return p[0] | p[1] << 8; }
static unsigned le32(const unsigned char *p) {
    return (unsigned)p[0] | p[1] << 8 | p[2] << 16 | (unsigned)p[3] << 24;
}

// A finished voice goes back to its pool; nothing is freed while thock runs.
static void done(void *ctx, AudioQueueRef q, AudioQueueBufferRef b) {
    (void)ctx; (void)q;
    Slot *slot = b->mUserData;
    slot->s->busy[slot->i] = false;
}

static bool load_wav(const char *path, Sound *s) {
    FILE *f = fopen(path, "rb");
    if (!f) { perror(path); return false; }
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    unsigned char *file = malloc(n);
    bool ok = n > 11 && file && fread(file, 1, n, f) == (size_t)n &&
              !memcmp(file, "RIFF", 4) && !memcmp(file + 8, "WAVE", 4);
    fclose(f);

    bool have_fmt = false, have_data = false;
    for (size_t o = 12; ok && o + 8 <= (size_t)n;) {
        const unsigned char *chunk = file + o, *id = chunk;
        size_t sz = le32(chunk + 4);
        if (o + 8 + sz > (size_t)n) { ok = false; break; }

        if (!memcmp(id, "fmt ", 4) && sz >= 16) {
            unsigned tag = le16(chunk + 8), ch = le16(chunk + 10),
                     rate = le32(chunk + 12), bits = le16(chunk + 22);
            // WAVE_FORMAT_EXTENSIBLE keeps the real format in the sub-format GUID.
            if (tag == 0xFFFE && sz >= 40) tag = le16(chunk + 24);
            bool pcm = tag == 1;
            ok = (pcm || tag == 3) && ch >= 1 && ch <= 2 && (bits == 16 || bits == 32);
            if (!ok) break;
            AudioStreamBasicDescription asbd = {0};
            asbd.mSampleRate = rate;
            asbd.mFormatID = kAudioFormatLinearPCM;
            asbd.mFormatFlags = pcm ? kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked
                                    : kAudioFormatFlagIsFloat;
            asbd.mBytesPerPacket = asbd.mBytesPerFrame = ch * bits / 8;
            asbd.mFramesPerPacket = 1;
            asbd.mChannelsPerFrame = ch;
            asbd.mBitsPerChannel = bits;
            ok = AudioQueueNewOutput(&asbd, done, NULL, NULL, NULL, 0, &s->queue) == noErr;
            have_fmt = true;
        } else if (!memcmp(id, "data", 4)) {
            if (!have_fmt) { ok = false; break; }
            for (int i = 0; i < POOL && ok; i++) {
                // Each voice holds the whole clip, so playback starts on the first enqueue.
                ok = AudioQueueAllocateBuffer(s->queue, sz, &s->buf[i]) == noErr;
                if (ok) {
                    memcpy(s->buf[i]->mAudioData, chunk + 8, sz);
                    s->buf[i]->mAudioDataByteSize = sz;
                    s->buf[i]->mUserData = &slots[nsounds][i];
                }
            }
            have_data = true;
            break;
        }
        o += 8 + sz + (sz & 1);
    }
    free(file);
    return ok && have_data;
}

static bool add_sound(const char *dir, const char *file) {
    if (nsounds >= MAX_SOUNDS) return false;
    size_t len = strlen(file);
    if (len < 5 || strcmp(file + len - 4, ".wav")) return true;

    Sound *s = &sounds[nsounds];
    memset(s, 0, sizeof *s);
    s->name = strndup(file, len - 4);
    for (size_t i = 0; i < sizeof specials / sizeof *specials; i++)
        if (!strcmp(s->name, specials[i].name)) s->special = true;
    for (int i = 0; i < POOL; i++) slots[nsounds][i] = (Slot){s, i};

    char path[PATH_MAX];
    snprintf(path, sizeof path, "%s/%s", dir, file);
    if (!load_wav(path, s)) { fprintf(stderr, "thock: cannot load %s\n", path); return false; }
    if (AudioQueueSetParameter(s->queue, kAudioQueueParam_Volume, 1) != noErr ||
        AudioQueueStart(s->queue, NULL) != noErr) { fprintf(stderr, "thock: cannot start %s\n", path); return false; }

    if (!s->special) generic[ngeneric++] = s;
    nsounds++;
    return true;
}

static bool load_dir(const char *dir) {
    DIR *d = opendir(dir);
    if (!d) return false;
    struct dirent *e;
    bool ok = true;
    while (ok && (e = readdir(d)))
        if (e->d_type == DT_REG || e->d_type == DT_UNKNOWN) ok = add_sound(dir, e->d_name);
    closedir(d);
    return ok;
}

static bool play(Sound *s) {
    if (!s) return false;
    for (int i = 0; i < POOL; i++)
        if (!s->busy[i]) {
            s->busy[i] = true;
            // busy stays true on failure so a broken voice is skipped instead of retried.
            AudioQueueEnqueueBuffer(s->queue, s->buf[i], 0, NULL);
            return true;
        }
    return false; // all voices in use: drop rather than queue up and lag behind the fingers
}

static Sound *pick(int key) {
    for (size_t i = 0; i < sizeof specials / sizeof *specials; i++)
        if (specials[i].code == key)
            for (int j = 0; j < nsounds; j++)
                if (!strcmp(sounds[j].name, specials[i].name)) return &sounds[j];
    return ngeneric ? generic[arc4random_uniform(ngeneric)] : NULL;
}

// ---- events ---------------------------------------------------------------------

static CGEventRef on_event(CGEventTapProxy p, CGEventType type, CGEventRef ev, void *ref) {
    (void)p; (void)ref;
    if (type == kCGEventTapDisabledByTimeout) { CGEventTapEnable(tap, true); return ev; }
    if (type == kCGEventKeyDown)
        play(pick((int)CGEventGetIntegerValueField(ev, kCGKeyboardEventKeycode)));
    return ev;
}

static void pump(double seconds) {
    CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, false);
}

int main(int argc, char **argv) {
    const char *dir = NULL;
    bool selftest = false;
    for (int i = 1; i < argc; i++)
        if (!strcmp(argv[i], "-v") && i + 1 < argc) volume = atof(argv[++i]);
        else if (!strcmp(argv[i], "-t")) selftest = true;
        else dir = argv[i];

    char packs[PATH_MAX], chosen[PATH_MAX];
    snprintf(packs, sizeof packs, "%s/Library/Application Support/thock/packs", getenv("HOME"));
    if (!dir) {
        if (!default_dir(chosen, sizeof chosen, packs)) {
            fprintf(stderr, "thock: no sound pack in %s — download one from Thock › Settings\n", packs);
            return 1;
        }
        dir = chosen;
    }
    if (!load_dir(dir) || !nsounds || !ngeneric) {
        fprintf(stderr, "thock: need at least one generic .wav in %s\n", dir);
        return 1;
    }
    if (isnan(volume)) volume = pref_volume();
    set_volume(volume);

    if (selftest) {
        int played = 0;
        for (int i = 0; i < nsounds; i++) played += play(&sounds[i]), pump(0.25);
        pump(0.5);
        printf("thock: played %d/%d sounds from %s\n", played, nsounds, dir);
        return played == nsounds ? 0 : 1;
    }

    if (!AXIsProcessTrusted()) {
        fprintf(stderr, "thock: no Accessibility permission — System Settings › Privacy & Security › "
                        "Accessibility (or Thock menu bar › Settings)\n");
        return 2;
    }
    CFRunLoopSourceRef src = NULL;
    tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionListenOnly,
                           CGEventMaskBit(kCGEventKeyDown), on_event, NULL);
    if (tap) src = CFMachPortCreateRunLoopSource(NULL, tap, 0);
    if (!src) { fprintf(stderr, "thock: cannot create event tap\n"); return 2; }
    CFRunLoopAddSource(CFRunLoopGetMain(), src, kCFRunLoopCommonModes);
    CGEventTapEnable(tap, true);

    // Thock sends SIGHUP (`launchctl kill SIGHUP …`) after the volume preference changes.
    signal(SIGHUP, SIG_IGN);
    dispatch_source_t hangup = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGHUP, 0,
                                                      dispatch_get_main_queue());
    dispatch_source_set_event_handler(hangup, ^{
        CFPreferencesAppSynchronize(PREFS);
        volume = pref_volume();
        set_volume(volume);
    });
    dispatch_resume(hangup);

    CFRunLoopRun();
    return 0;
}
