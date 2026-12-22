// thock — system-wide keyboard sound for macOS. Engine inside the Thock app
// process (no daemon): the app calls thock_start/stop on its main thread.
//
// Listens to key-down events (listen-only tap: never modifies, logs or stores
// them) and mixes preloaded WAVs into one default-output AudioUnit. A key press
// claims a voice: no allocation, no file I/O.
//
// Exit codes become ThockStatus: THOCK_NO_AUDIO (1), THOCK_NO_PERMISSION (2),
// THOCK_NO_PACK (3). Files that are not a supported WAV are skipped.
//
// Sound file names: a special key name ("space", "return", "shift", ...) binds
// that file to the key; every other file joins the generic pool used for all
// remaining keys (one is picked at random per press, like Monkeytype).
// Modifier keys only sound when a file with their name exists.

#define _DARWIN_C_SOURCE
#include "thock.h"
#include <ApplicationServices/ApplicationServices.h>
#include <AudioToolbox/AudioToolbox.h>
#include <CoreFoundation/CoreFoundation.h>
#include <dirent.h>
#include <math.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

#define PREFS CFSTR("io.github.vactuzx-dot.thock")
#define VOICES 32
#define MAX_SOUNDS 32
#define OUT_RATE 44100.0
#define IDLE_STOP 5.0  // seconds without a key press before audio IO stops (restarting costs a few ms)
#define IO_FRAMES 256  // ~6 ms of output buffering; the default 512 doubles the key-to-sound delay

typedef struct {
    char *name;
    bool special;
    float *pcm;    // interleaved stereo
    size_t frames;
    double step;   // source frames per output frame (1 for 44.1 kHz files)
} Sound;

// Main thread sets pos, then publishes `sound`; the render thread owns both until it stores NULL.
typedef struct {
    _Atomic(const Sound *) sound;
    double pos;
} Voice;

static Sound sounds[MAX_SOUNDS];
static int nsounds;
static Sound *generic[MAX_SOUNDS];
static int ngeneric;
static Voice voices[VOICES];
static AudioUnit output;
static _Atomic float gain = 1;
static CFAbsoluteTime last_press;
static double volume = NAN; // NAN until the preferences set it
static CFMachPortRef tap;
static CFRunLoopSourceRef tap_source;
static CFRunLoopTimerRef housekeeper;
static bool running; // set on the main thread only

static const struct { int code; const char *name; } specials[] = {
    {36, "return"}, {48, "tab"},     {49, "space"},    {51, "delete"},
    {53, "escape"}, {55, "command"}, {54, "command"},  {56, "shift"},
    {60, "shift"},  {57, "capslock"}, {58, "option"},  {61, "option"},
    {59, "control"}, {62, "control"}, {63, "fn"},
    {123, "left"},  {124, "right"},  {125, "down"},    {126, "up"},
};

// Modifier keys arrive as flagsChanged events: the keycode and the flag its press raises.
static const struct { int code; CGEventFlags flag; } modflags[] = {
    {56, kCGEventFlagMaskShift},      {60, kCGEventFlagMaskShift},
    {55, kCGEventFlagMaskCommand},    {54, kCGEventFlagMaskCommand},
    {58, kCGEventFlagMaskAlternate},  {61, kCGEventFlagMaskAlternate},
    {59, kCGEventFlagMaskControl},    {62, kCGEventFlagMaskControl},
    {57, kCGEventFlagMaskAlphaShift}, {63, kCGEventFlagMaskSecondaryFn},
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

static void set_volume(double v) { atomic_store(&gain, (float)v); }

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

    unsigned ch = 0, bits = 0;
    bool pcm = false, have_fmt = false, have_data = false;
    for (size_t o = 12; ok && o + 8 <= (size_t)n;) {
        const unsigned char *chunk = file + o, *id = chunk;
        size_t sz = le32(chunk + 4);
        if (o + 8 + sz > (size_t)n) { ok = false; break; }

        if (!memcmp(id, "fmt ", 4) && sz >= 16) {
            unsigned tag = le16(chunk + 8), rate = le32(chunk + 12);
            ch = le16(chunk + 10);
            bits = le16(chunk + 22);
            // WAVE_FORMAT_EXTENSIBLE keeps the real format at the start of the sub-format
            // GUID, 24 bytes into the format body (which begins after the chunk header).
            if (tag == 0xFFFE && sz >= 40) tag = le16(chunk + 8 + 24);
            pcm = tag == 1;
            ok = (pcm || tag == 3) && ch >= 1 && ch <= 2 && (bits == 16 || bits == 32) && rate;
            if (!ok) break;
            s->step = rate / OUT_RATE;
            have_fmt = true;
        } else if (!memcmp(id, "data", 4)) {
            if (!have_fmt) { ok = false; break; }
            s->frames = sz / (ch * bits / 8);
            s->pcm = malloc(s->frames * 2 * sizeof *s->pcm);
            ok = s->frames && s->pcm;
            for (size_t i = 0; ok && i < s->frames * 2; i++) {
                const unsigned char *p = chunk + 8 + (i / 2 * ch + (ch == 2 ? i % 2 : 0)) * (bits / 8);
                if (bits == 16) s->pcm[i] = (int16_t)le16(p) / 32768.0f;
                else if (pcm) s->pcm[i] = (int32_t)le32(p) / 2147483648.0f;
                else { uint32_t u = le32(p); memcpy(&s->pcm[i], &u, 4); }
            }
            have_data = true;
            break;
        }
        o += 8 + sz + (sz & 1);
    }
    free(file);
    return ok && have_data;
}

// One unreadable file must not take the whole engine down: skip it, keep the rest.
static void add_sound(const char *path, const char *file) {
    if (nsounds >= MAX_SOUNDS) return;
    size_t len = strlen(file);
    if (len < 5 || strcmp(file + len - 4, ".wav")) return;

    Sound *s = &sounds[nsounds];
    memset(s, 0, sizeof *s);
    s->name = strndup(file, len - 4);
    for (size_t i = 0; i < sizeof specials / sizeof *specials; i++)
        if (!strcmp(s->name, specials[i].name)) s->special = true;

    if (load_wav(path, s)) {
        if (!s->special) generic[ngeneric++] = s;
        nsounds++;
    } else {
        fprintf(stderr, "thock: skipping %s: not a supported WAV\n", path);
        free(s->pcm);
        free(s->name);
        memset(s, 0, sizeof *s);
    }
}

static bool load_dir(const char *dir) {
    DIR *d = opendir(dir);
    if (!d) return false;
    struct dirent *e;
    while ((e = readdir(d))) {
        char path[PATH_MAX];
        struct stat st;
        // stat, not d_type: a symlink to a WAV is a WAV.
        if (snprintf(path, sizeof path, "%s/%s", dir, e->d_name) < (int)sizeof path &&
            !stat(path, &st) && S_ISREG(st.st_mode))
            add_sound(path, e->d_name);
    }
    closedir(d);
    return true;
}

// Render thread: no locks, no allocation, no I/O.
static OSStatus render(void *ref, AudioUnitRenderActionFlags *flags, const AudioTimeStamp *ts,
                       UInt32 bus, UInt32 n, AudioBufferList *io) {
    (void)ref; (void)flags; (void)ts; (void)bus;
    float *out = io->mBuffers[0].mData, volume_now = atomic_load(&gain);
    memset(out, 0, io->mBuffers[0].mDataByteSize);
    for (int v = 0; v < VOICES; v++) {
        const Sound *s = atomic_load_explicit(&voices[v].sound, memory_order_acquire);
        if (!s) continue;
        double pos = voices[v].pos;
        for (UInt32 f = 0; f < n && (size_t)pos < s->frames; f++, pos += s->step) {
            out[2 * f] += s->pcm[2 * (size_t)pos] * volume_now;
            out[2 * f + 1] += s->pcm[2 * (size_t)pos + 1] * volume_now;
        }
        voices[v].pos = pos;
        if ((size_t)pos >= s->frames) atomic_store_explicit(&voices[v].sound, NULL, memory_order_release);
    }
    return noErr;
}

static bool audio_running(void) {
    UInt32 running = 0, size = sizeof running;
    AudioUnitGetProperty(output, kAudioOutputUnitProperty_IsRunning, kAudioUnitScope_Global, 0, &running, &size);
    return running;
}

// The default-output unit follows the system's output device by itself.
static void audio_close(void) {
    if (!output) return;
    AudioOutputUnitStop(output);
    AudioUnitUninitialize(output);
    AudioComponentInstanceDispose(output);
    output = NULL;
}

// Never leaves a half-built unit behind: a failure disposes what was allocated.
static bool audio_open(void) {
    AudioComponentDescription want = {kAudioUnitType_Output, kAudioUnitSubType_DefaultOutput,
                                      kAudioUnitManufacturer_Apple, 0, 0};
    AudioComponent component = AudioComponentFindNext(NULL, &want);
    AudioStreamBasicDescription format = {
        .mSampleRate = OUT_RATE, .mFormatID = kAudioFormatLinearPCM,
        .mFormatFlags = kAudioFormatFlagsNativeFloatPacked,
        .mBytesPerPacket = 8, .mFramesPerPacket = 1, .mBytesPerFrame = 8,
        .mChannelsPerFrame = 2, .mBitsPerChannel = 32,
    };
    AURenderCallbackStruct callback = {render, NULL};
    if (!component || AudioComponentInstanceNew(component, &output)) return false;
    if (AudioUnitSetProperty(output, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, 0,
                             &format, sizeof format) ||
        AudioUnitSetProperty(output, kAudioUnitProperty_SetRenderCallback, kAudioUnitScope_Input, 0,
                             &callback, sizeof callback) ||
        AudioUnitInitialize(output)) {
        audio_close();
        return false;
    }
    // Best effort: a device that refuses keeps its default buffer and still plays.
    UInt32 frames = IO_FRAMES;
    AudioUnitSetProperty(output, kAudioDevicePropertyBufferFrameSize, kAudioUnitScope_Global, 0,
                         &frames, sizeof frames);
    return true;
}

// Frees every loaded sound and resets the counts; call only with audio stopped,
// so the render thread cannot still be reading a pcm buffer.
static void free_sounds(void) {
    for (int i = 0; i < nsounds; i++) {
        free(sounds[i].pcm);
        free(sounds[i].name);
        memset(&sounds[i], 0, sizeof sounds[i]);
    }
    nsounds = 0;
    ngeneric = 0;
    memset(generic, 0, sizeof generic);
}

// Runs every 5 s on the main thread.
static void housekeeping(CFRunLoopTimerRef timer, void *info) {
    (void)timer; (void)info;
    // A tap the system switched off (Accessibility taken away, or a callback that ran too long
    // and could not be re-enabled) leaves an engine that looks alive but hears nothing. Stop, so
    // that Thock's retry loop reports the permission as missing until the grant comes back.
    if (!CGEventTapIsEnabled(tap)) { thock_stop(); return; }
    if (CFAbsoluteTimeGetCurrent() - last_press > IDLE_STOP && audio_running()) AudioOutputUnitStop(output);
}

static bool play(const Sound *s) {
    if (!s) return false;
    last_press = CFAbsoluteTimeGetCurrent();
    if (!audio_running() && AudioOutputUnitStart(output) != noErr) return false;
    for (int v = 0; v < VOICES; v++)
        if (!atomic_load_explicit(&voices[v].sound, memory_order_acquire)) {
            voices[v].pos = 0;
            atomic_store_explicit(&voices[v].sound, s, memory_order_release);
            return true;
        }
    return false; // all voices in use: drop rather than queue up and lag behind the fingers
}

// The file named after this key ("space.wav" for keycode 49), or NULL when there is none.
static Sound *special_for(int key) {
    for (size_t i = 0; i < sizeof specials / sizeof *specials; i++)
        if (specials[i].code == key)
            for (int j = 0; j < nsounds; j++)
                if (!strcmp(sounds[j].name, specials[i].name)) return &sounds[j];
    return NULL;
}

static Sound *pick(int key) {
    Sound *s = special_for(key);
    return s ? s : ngeneric ? generic[arc4random_uniform(ngeneric)] : NULL;
}

// ---- events ---------------------------------------------------------------------

static CGEventFlags flags_seen;

static CGEventRef on_event(CGEventTapProxy p, CGEventType type, CGEventRef ev, void *ref) {
    (void)p; (void)ref;
    if (type == kCGEventTapDisabledByTimeout) { CGEventTapEnable(tap, true); return ev; }
    int key = (int)CGEventGetIntegerValueField(ev, kCGKeyboardEventKeycode);
    if (type == kCGEventKeyDown) {
        play(pick(key));
    } else if (type == kCGEventFlagsChanged) {
        // A press raises the key's flag; Caps Lock keeps its flag until the next press, so
        // compare with the previous event. Modifiers without their own file stay silent.
        CGEventFlags now = CGEventGetFlags(ev);
        for (size_t i = 0; i < sizeof modflags / sizeof *modflags; i++)
            if (modflags[i].code == key && (now & modflags[i].flag) && !(flags_seen & modflags[i].flag)) {
                Sound *s = special_for(key);
                if (s) play(s);
            }
        flags_seen = now;
    }
    return ev;
}

static void pump(double seconds) {
    CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, false);
}

// ---- engine API (main thread only) ----------------------------------------------

ThockStatus thock_start(void) {
    thock_stop(); // a start over a running engine is a restart: everything is rebuilt

    if (!AXIsProcessTrusted()) return THOCK_NO_PERMISSION;

    CFPreferencesAppSynchronize(PREFS);
    volume = pref_volume();
    set_volume(volume);

    char packs[PATH_MAX], chosen[PATH_MAX];
    snprintf(packs, sizeof packs, "%s/Library/Application Support/thock/packs", getenv("HOME"));
    if (!default_dir(chosen, sizeof chosen, packs)) return THOCK_NO_PACK;
    load_dir(chosen);
    if (!nsounds || !ngeneric) {
        free_sounds();
        return THOCK_NO_PACK;
    }
    if (!audio_open()) {
        free_sounds();
        return THOCK_NO_AUDIO;
    }

    tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionListenOnly,
                           CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventFlagsChanged),
                           on_event, NULL);
    if (tap) tap_source = CFMachPortCreateRunLoopSource(NULL, tap, 0);
    if (!tap_source) {
        if (tap) CFRelease(tap);
        tap = NULL;
        audio_close();
        free_sounds();
        return THOCK_NO_PERMISSION;
    }
    CFRunLoopAddSource(CFRunLoopGetMain(), tap_source, kCFRunLoopCommonModes);
    CGEventTapEnable(tap, true);
    housekeeper = CFRunLoopTimerCreate(NULL, CFAbsoluteTimeGetCurrent() + 5, 5, 0, 0, housekeeping, NULL);
    CFRunLoopAddTimer(CFRunLoopGetMain(), housekeeper, kCFRunLoopCommonModes);

    running = true;
    return THOCK_OK;
}

void thock_stop(void) {
    if (!running) return;
    running = false;

    if (housekeeper) {
        CFRunLoopRemoveTimer(CFRunLoopGetMain(), housekeeper, kCFRunLoopCommonModes);
        CFRelease(housekeeper);
        housekeeper = NULL;
    }
    if (tap) {
        CGEventTapEnable(tap, false);
        if (tap_source) {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), tap_source, kCFRunLoopCommonModes);
            CFRelease(tap_source);
            tap_source = NULL;
        }
        CFMachPortInvalidate(tap);
        CFRelease(tap);
        tap = NULL;
    }

    // Park every voice first, so the render thread reads nothing after the pcm buffers go.
    for (int v = 0; v < VOICES; v++) atomic_store_explicit(&voices[v].sound, NULL, memory_order_release);
    audio_close();
    free_sounds();
    flags_seen = 0;
    last_press = 0;
}

bool thock_running(void) { return running; }

void thock_set_volume(double v) { set_volume(v < 0 ? 0 : v > 1 ? 1 : v); }

int thock_selftest(const char *dir_or_NULL) {
    const char *dir = dir_or_NULL;
    char packs[PATH_MAX], chosen[PATH_MAX];
    if (!dir) {
        snprintf(packs, sizeof packs, "%s/Library/Application Support/thock/packs", getenv("HOME"));
        if (!default_dir(chosen, sizeof chosen, packs)) {
            fprintf(stderr, "thock: no sound pack in %s — download one from Thock › Settings\n", packs);
            return THOCK_NO_PACK;
        }
        dir = chosen;
    }
    load_dir(dir);
    if (!nsounds || !ngeneric) {
        fprintf(stderr, "thock: need at least one generic .wav in %s\n", dir);
        free_sounds();
        return THOCK_NO_PACK;
    }
    if (isnan(volume)) volume = pref_volume();
    set_volume(volume);
    if (!audio_open()) {
        fprintf(stderr, "thock: cannot open the audio output\n");
        free_sounds();
        return THOCK_NO_AUDIO;
    }

    // Twice over: a sound counts only if the render thread consumed it to the end.
    int played = 0;
    for (int i = 0; i < 2 * nsounds; i++) {
        bool started = play(&sounds[i % nsounds]);
        pump(sounds[i % nsounds].frames / sounds[i % nsounds].step / OUT_RATE + 0.15);
        played += started && !atomic_load(&voices[0].sound);
    }
    printf("thock: played %d/%d sounds from %s\n", played, 2 * nsounds, dir);
    bool all = played == 2 * nsounds; // read before free_sounds() zeroes the count

    audio_close();
    free_sounds();
    return all ? THOCK_OK : THOCK_NO_AUDIO;
}
