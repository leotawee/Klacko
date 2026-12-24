// Klacko for Windows x64: a tray icon that plays a sound for every key press.
// The low-level hook only looks at which key went down; nothing is stored or sent.
//
// Packs: %APPDATA%\thock\packs\<name>\*.wav (same naming rules as the macOS app).
// Settings: HKCU\Software\thock (enabled, volume 0..100, pack).
// Klacko.exe -t : load the pack, play every sound, exit 0 when all of them finished.
// Updates: an installed copy looks at the newest GitHub release; a press on "Yes" downloads its
// MSI, checks the signature (src/update.h) and hands it to Windows Installer.
#define COBJMACROS
#include <windows.h>
#include <shellapi.h>
#include <winhttp.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <xaudio2.h>
#include <mmdeviceapi.h>
#include <wchar.h>
#include "../src/wav.h"
#include "../src/update.h"

#define APP L"Klacko"
#define WIDE(x) L##x
#define TEXT_OF(x) WIDE(x) // VERSION comes from the Makefile as a narrow string
#define KEY L"Software\\thock"
#define SOUNDS_HOST L"raw.githubusercontent.com"
// Monkeytype's GPL-3.0 repository, pinned to one commit (same as the macOS app).
#define SOUNDS_PATH L"/monkeytypegame/monkeytype/b03a2876651ae88743037329418e94128a29a317/frontend/static/sounds/"
#define MAX_SOUNDS 32
#define VOICES 32
#define WM_TRAY (WM_APP + 1)
#define WM_PACK_DONE (WM_APP + 2)
#define WM_CHECKED (WM_APP + 3)
#define WM_FETCHED (WM_APP + 4)
#define REPO L"/leotawee/Klacko"
#define TIMER_UPDATES 1
#define TIMER_LOGO 2   // on the Settings window while it is visible
#define TIMER_SPIN 3   // on the Settings window while a pack downloads
#define TIMER_RETRY 4  // on the hidden window: whatever stopped the sound may have been fixed
#define WM_SHOW (WM_APP + 5)
#define WM_AUDIO_LOST (WM_APP + 6)
#define RUN_KEY L"Software\\Microsoft\\Windows\\CurrentVersion\\Run"
#define APPROVED_KEY L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"
#define MAX_MSI (16 << 20)

enum { ID_ENABLED = 1, ID_FOLDER, ID_SETTINGS, ID_ABOUT, ID_QUIT, ID_UPDATE, ID_LOGIN, ID_VOLUME = 100, ID_PACK = 300, ID_GET = 400 }; // volume ids run up to ID_VOLUME + 100
enum { G_STATUS = 1, G_ENABLED, G_VOLUME, G_PACK, G_DOWNLOAD, G_OPEN_FOLDER, G_ABOUT, G_QUIT };

static const struct { DWORD vk; const char *name; bool modifier; } specials[] = {
    {VK_RETURN, "return", false},  {VK_TAB, "tab", false},        {VK_SPACE, "space", false},
    {VK_BACK, "delete", false},    {VK_ESCAPE, "escape", false},  {VK_LEFT, "left", false},
    {VK_RIGHT, "right", false},    {VK_UP, "up", false},          {VK_DOWN, "down", false},
    {VK_LSHIFT, "shift", true},    {VK_RSHIFT, "shift", true},    {VK_LCONTROL, "control", true},
    {VK_RCONTROL, "control", true}, {VK_LMENU, "option", true},   {VK_RMENU, "option", true},
    {VK_LWIN, "command", true},    {VK_RWIN, "command", true},    {VK_CAPITAL, "capslock", true},
};

// Monkeytype "play sound on click" ids, the same list as the macOS app: click<id>/<n>.wav from 1.
static const struct { int id; const wchar_t *name; } online[] = {
    {1, L"click"}, {2, L"beep"}, {3, L"pop"}, {4, L"nk creams"}, {5, L"typewriter"}, {6, L"osu"},
    {7, L"hitmarker"}, {14, L"fist fight"}, {15, L"rubber keys"}, {16, L"fart"},
    {17, L"akko lavenders"}, {18, L"cherrymx black abs"}, {19, L"cherrymx black pbt"},
    {20, L"cherrymx blue abs"}, {21, L"cherrymx blue pbt"}, {22, L"cherrymx brown pbt"},
    {23, L"kailih box white"}, {24, L"razer green"}, {25, L"tealios v2"}, {26, L"trust gxt"},
};
#define DEFAULT_PACK 3 // nk creams

typedef struct { char name[64]; bool special; float *pcm; size_t frames; unsigned rate; } Sound;

static Sound sounds[MAX_SOUNDS];
static int nsounds, generic[MAX_SOUNDS], ngeneric;
static IXAudio2 *audio;
static IXAudio2MasteringVoice *master;
static IXAudio2SourceVoice *voices[VOICES];
static wchar_t device[128]; // the output the engine was opened on
static HHOOK hook;
static HWND window, settings;
static wchar_t packs[MAX_PATH], packnames[50][64];
static DWORD enabled = 1, volume = 40;
static bool down[256], downloading;
static void command(int id);
static bool starts_at_login(void);
static void settings_fill_packs(void);
static void open_settings(void);
static void settings_sync(void);
static void tray(DWORD message);

// ---- settings -------------------------------------------------------------------

static DWORD reg_dword(const wchar_t *name, DWORD fallback) {
    DWORD v, size = sizeof v;
    return RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_REG_DWORD, NULL, &v, &size) ? fallback : v;
}

static void reg_set(const wchar_t *name, DWORD type, const void *data, DWORD size) {
    RegSetKeyValueW(HKEY_CURRENT_USER, KEY, name, type, data, size);
}

// ---- audio ----------------------------------------------------------------------

// In no mingw import library, so spelled out (mmdeviceapi.h).
static const GUID DEVICE_ENUMERATOR = {0xbcde0395, 0xe52f, 0x467c, {0x8e, 0x3d, 0xc4, 0x57, 0x92, 0x91, 0x69, 0x2e}};
static const GUID DEVICE_ENUMERATOR_IID = {0xa95664d2, 0x9614, 0x4f35, {0xa7, 0x46, 0xde, 0x8d, 0xb6, 0x36, 0x17, 0xe6}};

// The id of the output Windows currently plays on, empty when there is none.
static void default_device(wchar_t id[128]) {
    IMMDeviceEnumerator *devices = NULL;
    IMMDevice *output = NULL;
    LPWSTR text = NULL;
    id[0] = 0;
    if (FAILED(CoCreateInstance(&DEVICE_ENUMERATOR, NULL, CLSCTX_ALL, &DEVICE_ENUMERATOR_IID,
                                (void **)&devices)))
        return;
    if (SUCCEEDED(IMMDeviceEnumerator_GetDefaultAudioEndpoint(devices, eRender, eConsole, &output)) &&
        SUCCEEDED(IMMDevice_GetId(output, &text))) {
        wcsncpy(id, text, 127);
        id[127] = 0;
        CoTaskMemFree(text);
    }
    if (output) IMMDevice_Release(output);
    IMMDeviceEnumerator_Release(devices);
}

static bool audio_open(void) {
    default_device(device);
    if (FAILED(XAudio2Create(&audio, 0, XAUDIO2_DEFAULT_PROCESSOR)) ||
        FAILED(IXAudio2_CreateMasteringVoice(audio, &master, 0, 0, 0, NULL, NULL, AudioCategory_GameEffects)))
        return false;
    WAVEFORMATEX format = {WAVE_FORMAT_IEEE_FLOAT, 2, 44100, 44100 * 8, 8, 32, 0};
    for (int v = 0; v < VOICES; v++)
        if (FAILED(IXAudio2_CreateSourceVoice(audio, &voices[v], &format, 0, XAUDIO2_DEFAULT_FREQ_RATIO,
                                              NULL, NULL, NULL)) ||
            FAILED(IXAudio2SourceVoice_Start(voices[v], 0, XAUDIO2_COMMIT_NOW)))
            return false;
    return true;
}

static void audio_close(void) {
    if (audio) IXAudio2_Release(audio); // destroys every voice with it
    audio = NULL;
    master = NULL;
    memset(voices, 0, sizeof voices);
}

static int queued(int v) {
    XAUDIO2_VOICE_STATE state;
    IXAudio2SourceVoice_GetState(voices[v], &state, XAUDIO2_VOICE_NOSAMPLESPLAYED);
    return state.BuffersQueued;
}

static bool play(int i) {
    if (!audio) return false;
    for (int v = 0; v < VOICES; v++) {
        if (queued(v)) continue;
        XAUDIO2_BUFFER buffer = {.Flags = XAUDIO2_END_OF_STREAM,
                                 .AudioBytes = (UINT32)(sounds[i].frames * 8),
                                 .pAudioData = (const BYTE *)sounds[i].pcm};
        IXAudio2SourceVoice_SetSourceSampleRate(voices[v], sounds[i].rate);
        IXAudio2SourceVoice_SetVolume(voices[v], volume / 100.0f, XAUDIO2_COMMIT_NOW);
        if (SUCCEEDED(IXAudio2SourceVoice_SubmitSourceBuffer(voices[v], &buffer, NULL))) return true;
        // The engine died with its device. Not closed here: this runs inside the keyboard hook,
        // and Windows drops a hook that is slow. TIMER_RETRY opens it again.
        PostMessageW(window, WM_AUDIO_LOST, 0, 0);
        return false;
    }
    return false; // all voices busy: drop rather than lag behind the fingers
}

static void apply_volume(void) { // as on macOS, the change is heard in what is already ringing
    for (int v = 0; audio && v < VOICES; v++)
        IXAudio2SourceVoice_SetVolume(voices[v], volume / 100.0f, XAUDIO2_COMMIT_NOW);
}

// ---- packs ----------------------------------------------------------------------

static void unload(void) {
    audio_close(); // first: a voice may still be reading a buffer
    for (int i = 0; i < nsounds; i++) free(sounds[i].pcm);
    nsounds = ngeneric = 0;
}

static void load_dir(const wchar_t *dir) {
    wchar_t pattern[MAX_PATH], path[MAX_PATH];
    WIN32_FIND_DATAW found;
    swprintf(pattern, MAX_PATH, L"%ls\\*.wav", dir);
    HANDLE h = FindFirstFileW(pattern, &found);
    if (h == INVALID_HANDLE_VALUE) return;
    do {
        if (nsounds >= MAX_SOUNDS || swprintf(path, MAX_PATH, L"%ls\\%ls", dir, found.cFileName) < 0) continue;
        Sound *s = &sounds[nsounds];
        if (!wav_read(_wfopen(path, L"rb"), &s->pcm, &s->frames, &s->rate)) continue; // skip bad files
        if (s->rate < XAUDIO2_MIN_SAMPLE_RATE || s->rate > XAUDIO2_MAX_SAMPLE_RATE) {
            free(s->pcm);
            continue;
        }
        if (!WideCharToMultiByte(CP_UTF8, 0, found.cFileName, -1, s->name, sizeof s->name, NULL, NULL))
            s->name[0] = 0;
        char *dot = strrchr(s->name, '.');
        if (dot) *dot = 0;
        s->special = false;
        for (size_t i = 0; i < ARRAYSIZE(specials); i++)
            if (!_stricmp(s->name, specials[i].name)) s->special = true;
        if (!s->special) generic[ngeneric++] = nsounds;
        nsounds++;
    } while (FindNextFileW(h, &found));
    FindClose(h);
}

// A folder without recordings (an interrupted or emptied download) is not a pack.
static bool has_waves(const wchar_t *name) {
    wchar_t pattern[MAX_PATH];
    WIN32_FIND_DATAW found;
    swprintf(pattern, MAX_PATH, L"%ls\\%ls\\*.wav", packs, name);
    HANDLE h = FindFirstFileW(pattern, &found);
    if (h == INVALID_HANDLE_VALUE) return false;
    FindClose(h);
    return true;
}

static int list_packs(void) {
    wchar_t pattern[MAX_PATH];
    WIN32_FIND_DATAW found;
    int n = 0;
    swprintf(pattern, MAX_PATH, L"%ls\\*", packs);
    HANDLE h = FindFirstFileW(pattern, &found);
    if (h == INVALID_HANDLE_VALUE) return 0;
    do
        if ((found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) && found.cFileName[0] != L'.' &&
            !wcsstr(found.cFileName, L".part") && wcslen(found.cFileName) < 64 && n < 50 && has_waves(found.cFileName))
            wcscpy(packnames[n++], found.cFileName);
    while (FindNextFileW(h, &found));
    FindClose(h);
    return n;
}

// Loads the preferred pack, else the first one that has a usable generic sound.
static bool reload(void) {
    wchar_t dir[MAX_PATH], wanted[64] = L"";
    DWORD size = sizeof wanted;
    RegGetValueW(HKEY_CURRENT_USER, KEY, L"pack", RRF_RT_REG_SZ, NULL, wanted, &size);
    unload();
    int n = list_packs();
    for (int i = -1; i < n && !ngeneric; i++) {
        const wchar_t *name = i < 0 ? wanted : packnames[i];
        if (!*name) continue;
        unload();
        swprintf(dir, MAX_PATH, L"%ls\\%ls", packs, name);
        load_dir(dir);
    }
    if (!ngeneric) return false;
    if (!audio_open()) {
        audio_close();
        return false;
    }
    return true;
}

// ---- pack download ---------------------------------------------------------------

// "click4-nk-creams", the folder name the macOS app uses too.
static void pack_folder(int i, wchar_t out[64]) {
    swprintf(out, 64, L"click%d-%ls", online[i].id, online[i].name);
    for (wchar_t *c = out; *c; c++)
        if (*c == L' ') *c = L'-';
}

// What the lists show: "click4-nk-creams" reads as "nk creams"; other folders keep their name.
static void pack_title(const wchar_t *folder, wchar_t out[64]) {
    int skip = 0;
    wcscpy(out, folder);
    if (wcsncmp(folder, L"click", 5)) return;
    for (skip = 5; iswdigit(folder[skip]); skip++) {}
    if (skip == 5 || folder[skip] != L'-') return;
    wcscpy(out, folder + skip + 1);
    for (wchar_t *c = out; *c; c++)
        if (*c == L'-') *c = L' ';
}

// HTTP status of GET <path> with the body in buf; 0 on any transport error or a body that does
// not fit. Redirects from https to https are followed.
static DWORD fetch(HINTERNET connection, const wchar_t *path, BYTE *buf, DWORD cap, DWORD *len) {
    HINTERNET request = WinHttpOpenRequest(connection, L"GET", path, NULL, WINHTTP_NO_REFERER,
                                           WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
    DWORD status = 0, size = sizeof status, got = 0;
    bool ok = request && WinHttpSendRequest(request, NULL, 0, NULL, 0, 0, 0) &&
              WinHttpReceiveResponse(request, NULL) &&
              WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                                  NULL, &status, &size, NULL);
    for (*len = 0; ok && status == 200; *len += got) {
        ok = WinHttpReadData(request, buf + *len, cap - *len, &got);
        if (!got) break;
    }
    if (request) WinHttpCloseHandle(request);
    return ok && *len < cap ? status : 0;
}

// All or nothing: files land in a ".part" folder that is renamed once 404 ends the pack. A pack
// that is already there gets its files replaced. `chosen` indexes online[].
static DWORD WINAPI download(void *chosen) {
    int pack = (int)(INT_PTR)chosen;
    enum { CAP = 4 << 20 };
    BYTE *buf = malloc(CAP);
    HINTERNET session = WinHttpOpen(APP, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, NULL, NULL, 0);
    if (session) WinHttpSetTimeouts(session, 15000, 15000, 15000, 15000);
    HINTERNET connection = session ? WinHttpConnect(session, SOUNDS_HOST, INTERNET_DEFAULT_HTTPS_PORT, 0) : NULL;
    wchar_t part[MAX_PATH], done[MAX_PATH], file[MAX_PATH], folder[64];
    pack_folder(pack, folder);
    swprintf(done, MAX_PATH, L"%ls\\%ls", packs, folder);
    swprintf(part, MAX_PATH, L"%ls.part", done);
    CreateDirectoryW(part, NULL);

    int count = 0;
    DWORD len = 0, status = 0;
    while (buf && connection && count < MAX_SOUNDS) {
        wchar_t path[256];
        swprintf(path, 256, L"%lsclick%d/%d.wav", SOUNDS_PATH, online[pack].id, count + 1);
        status = fetch(connection, path, buf, CAP, &len);
        if (status != 200 || len < 44 || memcmp(buf, "RIFF", 4)) break;
        swprintf(file, MAX_PATH, L"%ls\\%d.wav", part, count + 1);
        FILE *f = _wfopen(file, L"wb");
        bool wrote = f && fwrite(buf, 1, len, f) == len;
        if (f && fclose(f)) wrote = false;
        if (!wrote) { status = 0; break; }
        count++;
    }
    bool ok = status == 404 && count;
    if (ok && !MoveFileW(part, done)) {
        for (int i = 1; ok && i <= count; i++) {
            wchar_t target[MAX_PATH];
            swprintf(file, MAX_PATH, L"%ls\\%d.wav", part, i);
            swprintf(target, MAX_PATH, L"%ls\\%d.wav", done, i);
            ok = MoveFileExW(file, target, MOVEFILE_REPLACE_EXISTING);
        }
        RemoveDirectoryW(part);
    }
    if (ok) { // the licence travels with the sounds, as on macOS
        swprintf(file, MAX_PATH, L"%ls\\SOURCE.txt", done);
        FILE *f = _wfopen(file, L"wb");
        if (f) {
            fprintf(f, "Source: https://%ls%lsclick%d/ - Monkeytype \"%ls\"\n"
                       "Licence: GPL-3.0 - https://github.com/monkeytypegame/monkeytype\n",
                    SOUNDS_HOST, SOUNDS_PATH, online[pack].id, online[pack].name);
            fclose(f);
        }
    }
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    free(buf);
    PostMessageW(window, WM_PACK_DONE, ok ? count : 0, pack);
    return 0;
}

static void start_download(int pack) {
    if (downloading) return;
    HANDLE thread = CreateThread(NULL, 0, download, (void *)(INT_PTR)pack, 0, NULL);
    if (thread) {
        downloading = true;
        CloseHandle(thread);
    }
}

// ---- updates ---------------------------------------------------------------------

// `found` and `package` are written by the worker thread before it posts its message and read
// by the window thread after it; `updating` keeps a second worker from starting in between.
static char found[32];           // the worker's answer
static char newest[32];          // a released version above this one, or empty
static wchar_t package[MAX_PATH]; // the verified MSI
static bool updating;

static HINTERNET github(HINTERNET *session) {
    *session = WinHttpOpen(APP, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, NULL, NULL, 0);
    if (!*session) return NULL;
    WinHttpSetTimeouts(*session, 15000, 15000, 15000, 30000);
    return WinHttpConnect(*session, L"github.com", INTERNET_DEFAULT_HTTPS_PORT, 0);
}

// releases/latest answers with a redirect to .../releases/tag/v<version>. lParam of WM_CHECKED:
// whether the user asked, and so wants to hear the answer either way; wParam: GitHub answered.
static DWORD WINAPI check(void *asked) {
    HINTERNET session, connection = github(&session);
    HINTERNET request = connection ? WinHttpOpenRequest(connection, L"GET", REPO L"/releases/latest", NULL,
                                                        WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES,
                                                        WINHTTP_FLAG_SECURE) : NULL;
    DWORD off = WINHTTP_DISABLE_REDIRECTS;
    wchar_t location[256];
    DWORD size = sizeof location;
    bool answered = request && WinHttpSetOption(request, WINHTTP_OPTION_DISABLE_FEATURE, &off, sizeof off) &&
                    WinHttpSendRequest(request, NULL, 0, NULL, 0, 0, 0) && WinHttpReceiveResponse(request, NULL) &&
                    WinHttpQueryHeaders(request, WINHTTP_QUERY_LOCATION, NULL, location, &size, NULL);
    wchar_t *tag = answered ? wcsstr(location, L"/releases/tag/v") : NULL;
    char version[32];
    unsigned part[3];
    answered = tag && WideCharToMultiByte(CP_UTF8, 0, tag + 15, -1, version, sizeof version, NULL, NULL) &&
               version_parse(version, part);
    found[0] = 0;
    if (answered && version_newer(version, VERSION)) strcpy(found, version);
    if (request) WinHttpCloseHandle(request);
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    PostMessageW(window, WM_CHECKED, answered, (LPARAM)asked);
    return 0;
}

// Downloads the MSI of `newest` with its signature; writes the MSI out only if they match.
static DWORD WINAPI get_update(void *unused) {
    (void)unused;
    HINTERNET session, connection = github(&session);
    BYTE *msi = malloc(MAX_MSI), signature[65];
    DWORD size = 0, signature_size = 0, temp;
    wchar_t path[256], dir[MAX_PATH];
    swprintf(path, 256, REPO L"/releases/download/v%hs/Klacko-%hs-windows-x64.msi", newest, newest);
    bool ok = msi && connection && fetch(connection, path, msi, MAX_MSI, &size) == 200;
    wcscat(path, L".sig");
    ok = ok && fetch(connection, path, signature, sizeof signature, &signature_size) == 200 &&
         update_signed(msi, size, signature, signature_size);
    temp = ok ? GetTempPathW(MAX_PATH, dir) : 0;
    ok = ok && temp && temp < MAX_PATH - 64;
    if (ok) {
        swprintf(package, MAX_PATH, L"%lsKlacko-%hs-windows-x64.msi", dir, newest);
        FILE *f = _wfopen(package, L"wb");
        ok = f && fwrite(msi, 1, size, f) == size;
        if (f && fclose(f)) ok = false;
    }
    free(msi);
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    PostMessageW(window, WM_FETCHED, ok, 0);
    return 0;
}

static void start_update_thread(LPTHREAD_START_ROUTINE work, bool asked) {
    if (updating) return;
    if (work == check) newest[0] = 0; // here, not in the thread: the button reads it meanwhile
    HANDLE thread = CreateThread(NULL, 0, work, (void *)(INT_PTR)asked, 0, NULL);
    if (thread) {
        updating = true;
        CloseHandle(thread);
    }
}

// Nothing is installed without a "Yes". The installer closes this copy, replaces it and starts
// the new one (windows/installer.wxs), and refuses anything older than what is installed.
static void offer_update(void) {
    static bool asking;
    if (asking || updating || !newest[0]) return;
    wchar_t text[128];
    swprintf(text, 128, L"Klacko %hs is available.\n\nDownload it, install it and restart?", newest);
    asking = true;
    int answer = MessageBoxW(window, text, APP, MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND);
    asking = false;
    if (answer == IDYES) start_update_thread(get_update, true);
    settings_sync();
}

static void run_installer(void) {
    wchar_t command[2 * MAX_PATH], system[MAX_PATH];
    UINT n = GetSystemDirectoryW(system, MAX_PATH);
    swprintf(command, 2 * MAX_PATH, L"\"%ls\\msiexec.exe\" /i \"%ls\" /qb", system, package);
    STARTUPINFOW startup = {.cb = sizeof startup};
    PROCESS_INFORMATION process;
    if (n && n < MAX_PATH && CreateProcessW(NULL, command, NULL, NULL, FALSE, 0, NULL, NULL, &startup, &process)) {
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    } else {
        MessageBoxW(window, L"Could not start Windows Installer.", APP, MB_ICONWARNING);
    }
}

// Only the copy the MSI installed updates itself; a build folder is left alone.
static bool installed(void) {
    wchar_t exe[MAX_PATH], local[MAX_PATH], home[MAX_PATH];
    DWORD n = GetModuleFileNameW(NULL, exe, MAX_PATH), m = GetEnvironmentVariableW(L"LOCALAPPDATA", local, MAX_PATH);
    if (!n || n >= MAX_PATH || !m || m >= MAX_PATH - 40) return false;
    swprintf(home, MAX_PATH, L"%ls\\Programs\\Klacko\\Klacko.exe", local);
    return !_wcsicmp(exe, home);
}

// ---- start at login -------------------------------------------------------------

// The Run value of this account. Task Manager switches an entry off without removing it, by
// setting an odd first byte under StartupApproved; the checkbox shows that too.
static bool starts_at_login(void) {
    BYTE state[12];
    DWORD size = sizeof state;
    if (!RegGetValueW(HKEY_CURRENT_USER, APPROVED_KEY, APP, RRF_RT_REG_BINARY, NULL, state, &size) && (state[0] & 1))
        return false;
    return !RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, APP, RRF_RT_REG_SZ, NULL, NULL, NULL);
}

static void write_login(bool on) {
    wchar_t exe[MAX_PATH], command[MAX_PATH + 16];
    DWORD n = GetModuleFileNameW(NULL, exe, MAX_PATH);
    if (!on) {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, APP);
    } else if (n && n < MAX_PATH) {
        swprintf(command, MAX_PATH + 16, L"\"%ls\" -login", exe);
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, APP, REG_SZ, command,
                        (DWORD)((wcslen(command) + 1) * sizeof *command));
    }
}

// ---- keys -----------------------------------------------------------------------

// xorshift: a different sound even for presses within one clock tick.
static unsigned next_random(void) {
    static unsigned state;
    if (!state) state = GetTickCount() | 1;
    state ^= state << 13;
    state ^= state >> 17;
    state ^= state << 5;
    return state;
}

static void key_down(DWORD vk, bool repeat) {
    bool modifier = false;
    for (size_t i = 0; i < ARRAYSIZE(specials); i++) {
        if (specials[i].vk != vk) continue;
        modifier = specials[i].modifier;
        if (modifier && repeat) return;
        for (int j = 0; j < nsounds; j++)
            if (!_stricmp(sounds[j].name, specials[i].name)) {
                play(j);
                return;
            }
    }
    // Modifiers without their own file stay silent, like on macOS.
    if (!modifier && ngeneric) play(generic[next_random() % (unsigned)ngeneric]);
}

static LRESULT CALLBACK on_key(int code, WPARAM w, LPARAM l) {
    if (code == HC_ACTION) {
        const KBDLLHOOKSTRUCT *k = (const KBDLLHOOKSTRUCT *)l;
        bool press = w == WM_KEYDOWN || w == WM_SYSKEYDOWN;
        if (k->vkCode < 256) {
            if (press && enabled) key_down(k->vkCode, down[k->vkCode]);
            down[k->vkCode] = press;
        }
    }
    return CallNextHookEx(NULL, code, w, l);
}

// ---- settings window ------------------------------------------------------------

// Same look as the macOS app: black, white, one grey, monospace, square outlines, no title bar.
// Rows are painted here and found again by their y position. The trackbar and the pack list are
// real controls so dragging, the keyboard and the dropdown keep working; they are restyled to match.
// Shown on start and by a left-click on the tray icon. Closing only hides it. Every action goes
// through command().

#define FG RGB(255, 255, 255)
#define DIM RGB(140, 140, 140)
#define LINE RGB(64, 64, 64)
#define EDGE RGB(102, 102, 102) // control outlines: 3:1 against black
#define BG RGB(0, 0, 0)
#define WIN_W 420
#define PAD 20
#define ROW_H 24
#define STEP 36
#define TOP 116 // first row, under the header

enum { R_STATUS, R_ENABLED, R_VOLUME, R_PACK, R_DOWNLOAD, R_NOTICE, R_LOGIN, R_UPDATE, R_OPEN_FOLDER, R_QUIT, R_COUNT, R_CLOSE, R_ABOUT };

static HFONT mono, mono_bold;
static HBRUSH bg_brush;
static int hover = -1; // row under the mouse, or -1

static int row_y(int row) {
    return TOP + row * STEP;
}

static RECT close_rect(void) {
    return (RECT){WIN_W - PAD - ROW_H, PAD, WIN_W - PAD, PAD + ROW_H};
}

// The about box sits left of the close box, as on macOS.
static RECT about_rect(void) {
    return (RECT){WIN_W - PAD - ROW_H - 32, PAD, WIN_W - PAD - 32, PAD + ROW_H};
}

// What the mouse is over: a row, the close or about box, or -1.
static int hit(int x, int y) {
    RECT close = close_rect();
    if (PtInRect(&close, (POINT){x, y})) return R_CLOSE;
    RECT about = about_rect();
    if (PtInRect(&about, (POINT){x, y})) return R_ABOUT;
    if (x < PAD || x >= WIN_W - PAD) return -1;
    for (int row = 0; row < R_COUNT; row++)
        if (y >= row_y(row) - 4 && y < row_y(row) + ROW_H + 4) return row;
    return -1;
}

// Rows that do something when clicked; the download row not while a download runs.
static bool clickable(int target) {
    return target == R_CLOSE || target == R_ABOUT || target == R_ENABLED || target == R_OPEN_FOLDER ||
           target == R_QUIT || (target == R_DOWNLOAD && !downloading) || (target == R_UPDATE && !updating) || target == R_LOGIN;
}

static RECT row_rect(int row) {
    return (RECT){PAD, row_y(row), WIN_W - PAD, row_y(row) + ROW_H};
}

static const wchar_t *status_text(void) {
    return !enabled      ? L"off"
           : downloading ? L"downloading sounds..."
           : !ngeneric   ? L"no sound pack - download one below"
           : !audio      ? L"no audio output available"
                         : L"running";
}

static wchar_t notice[64]; // the last thing worth saying: a download or an update check

static void say(const wchar_t *format, const wchar_t *what) {
    swprintf(notice, 64, format, what);
    if (settings) InvalidateRect(settings, NULL, FALSE);
}

static void settings_sync(void) {
    if (!settings) return;
    HWND slider = GetDlgItem(settings, G_VOLUME);
    SendMessageW(slider, TBM_SETPOS, TRUE, volume);
    InvalidateRect(settings, NULL, FALSE);
}

// Only when the packs on disk may have changed (window opened, dropdown opened, download finished):
// rebuilding it on every notification would reselect the saved pack while the user is still choosing.
static void settings_fill_packs(void) {
    if (!settings) return;
    HWND list = GetDlgItem(settings, G_PACK);
    SendMessageW(list, CB_RESETCONTENT, 0, 0);
    wchar_t wanted[64] = L"";
    DWORD size = sizeof wanted;
    RegGetValueW(HKEY_CURRENT_USER, KEY, L"pack", RRF_RT_REG_SZ, NULL, wanted, &size);
    int n = list_packs(), selected = -1;
    for (int i = 0; i < n; i++) {
        wchar_t title[64];
        pack_title(packnames[i], title);
        SendMessageW(list, CB_ADDSTRING, 0, (LPARAM)title);
        if (!wcscmp(packnames[i], wanted)) selected = i;
    }
    SendMessageW(list, CB_SETCURSEL, selected, 0);
    EnableWindow(list, n > 0); // an empty list that opens reads as broken
    InvalidateRect(settings, NULL, FALSE);
}

static void open_settings(void) {
    if (!settings) return;
    settings_fill_packs();
    settings_sync();
    ShowWindow(settings, SW_SHOW);
    SetForegroundWindow(settings);
}

// ---- painting --------------------------------------------------------------------

// An explicit length: TextOutW with -1 drew nothing on this toolchain.
static void draw_text(HDC dc, int x, int y, const wchar_t *text, COLORREF color) {
    SetTextColor(dc, color);
    TextOutW(dc, x, y, text, (int)wcslen(text));
}

static void draw_outline(HDC dc, RECT r, COLORREF color) {
    HBRUSH brush = CreateSolidBrush(color);
    FrameRect(dc, &r, brush);
    DeleteObject(brush);
}

// A square outline with the title inside; white and inverted while the mouse is over it.
static void draw_button(HDC dc, int row, const wchar_t *title, bool enabled_row) {
    RECT r = row_rect(row);
    bool lit = enabled_row && hover == row;
    if (lit) {
        HBRUSH brush = CreateSolidBrush(FG);
        FillRect(dc, &r, brush);
        DeleteObject(brush);
    }
    draw_outline(dc, r, lit ? FG : EDGE);
    SIZE size;
    GetTextExtentPoint32W(dc, title, (int)wcslen(title), &size);
    draw_text(dc, r.left + 12, r.top + (ROW_H - size.cy) / 2, title,
              !enabled_row ? DIM : lit ? BG : FG);
}

static void draw_row(HDC dc, int row) {
    RECT r = row_rect(row);
    switch (row) {
    case R_STATUS: {
        // [x] running, [ ] off, [!] no sound pack, [.] downloading
        const wchar_t *mark = !enabled ? L"[ ]" : downloading ? L"[.]" : !ngeneric || !audio ? L"[!]" : L"[x]";
        draw_text(dc, r.left, r.top, mark, FG);
        draw_text(dc, r.left + 48, r.top, status_text(), FG);
        break;
    }
    case R_ENABLED:
        draw_text(dc, r.left, r.top, enabled ? L"[x] play sound when i type" : L"[ ] play sound when i type", FG);
        break;
    case R_VOLUME: {
        draw_text(dc, r.left, r.top, L"volume", DIM);
        wchar_t percent[8];
        swprintf(percent, 8, L"%u%%", volume);
        RECT box = {r.right - 48, r.top, r.right, r.top + ROW_H};
        draw_outline(dc, box, EDGE);
        SIZE size;
        GetTextExtentPoint32W(dc, percent, (int)wcslen(percent), &size);
        draw_text(dc, box.right - 12 - size.cx, r.top, percent, FG);
        break;
    }
    case R_PACK:
        draw_text(dc, r.left, r.top, L"sound pack", DIM);
        break;
    case R_DOWNLOAD:
        draw_button(dc, row, downloading ? L"downloading..." : L"download a monkeytype pack", !downloading);
        break;
    case R_OPEN_FOLDER:
        draw_button(dc, row, L"show sounds folder", true);
        break;
    case R_NOTICE: {
        static unsigned spin;
        if (downloading) {
            wchar_t line[64];
            swprintf(line, 64, L"%lc %ls", L"|/-\\"[spin++ % 4], notice);
            draw_text(dc, r.left, r.top, line, DIM);
        } else {
            draw_text(dc, r.left, r.top, notice, DIM);
        }
        break;
    }
    case R_LOGIN:
        draw_text(dc, r.left, r.top, starts_at_login() ? L"[x] start Klacko at login" : L"[ ] start Klacko at login", FG);
        break;
    case R_UPDATE: {
        wchar_t title[64];
        if (newest[0]) swprintf(title, 64, updating ? L"downloading %hs..." : L"update to %hs", newest);
        else wcscpy(title, updating ? L"checking for updates..." : L"check for updates - version " TEXT_OF(VERSION));
        draw_button(dc, row, title, !updating);
        break;
    }
    case R_QUIT:
        draw_button(dc, row, L"quit Klacko", true);
        break;
    }
}

// The logo of the macOS app: a keyboard in box-drawing characters, one key down, a cursor.
static unsigned logo_tick;

static RECT logo_rect(void) {
    return (RECT){PAD, PAD, PAD + 140, PAD + 80};
}

static void draw_logo(HDC dc) {
    static const int order[] = {2, 0, 4, 1, 5, 3, 2, 1};
    int pressed = order[logo_tick % 8];
    const wchar_t *k[6];
    for (int i = 0; i < 6; i++) k[i] = i == pressed ? L"\u2588\u2588" : L"  ";
    wchar_t lines[5][20] = {L"┌──┬──┬──┬──┬──┐", L"", L"├──┼──┼──┴──┴──┤", L"", L"└──┴───────────┘"};
    swprintf(lines[1], 20, L"│%ls│%ls│%ls│%ls│%ls│", k[0], k[1], k[2], k[3], k[4]);
    swprintf(lines[3], 20, L"│%ls│      %lc    │", k[5], logo_tick % 2 ? L' ' : L'\u258c');
    TEXTMETRICW metrics;
    GetTextMetricsW(dc, &metrics);
    for (int i = 0; i < 5; i++) draw_text(dc, PAD, PAD + i * metrics.tmHeight, lines[i], FG);
}

static void paint(HDC dc, RECT client) {
    FillRect(dc, &client, bg_brush);
    SetBkMode(dc, TRANSPARENT);
    // header: the logo, the name in bold with what it is under it, then the boxes on the right
    SelectObject(dc, mono);
    draw_logo(dc);
    SelectObject(dc, mono_bold);
    draw_text(dc, PAD + 148, PAD + 22, L"Klacko", FG);
    SelectObject(dc, mono);
    draw_text(dc, PAD + 148, PAD + 48, L"typing sound", DIM);
    draw_text(dc, PAD + 148, PAD + 64, L"monkeytype style", DIM);
    RECT close = close_rect();
    bool close_lit = hover == R_CLOSE;
    if (close_lit) {
        HBRUSH brush = CreateSolidBrush(FG);
        FillRect(dc, &close, brush);
        DeleteObject(brush);
    }
    draw_outline(dc, close, close_lit ? FG : EDGE);
    draw_text(dc, close.left + 9, close.top + 5, L"x", close_lit ? BG : FG);
    RECT about = about_rect();
    bool about_lit = hover == R_ABOUT;
    if (about_lit) {
        HBRUSH brush = CreateSolidBrush(FG);
        FillRect(dc, &about, brush);
        DeleteObject(brush);
    }
    draw_outline(dc, about, about_lit ? FG : EDGE);
    draw_text(dc, about.left + 13, about.top + 5, L"i", about_lit ? BG : FG);
    // one rule under the header
    draw_outline(dc, (RECT){PAD, TOP - 12, WIN_W - PAD, TOP - 11}, LINE);
    for (int row = 0; row < R_COUNT; row++) draw_row(dc, row);
}

static void on_paint(HWND h) {
    PAINTSTRUCT ps;
    HDC screen = BeginPaint(h, &ps);
    RECT client;
    GetClientRect(h, &client);
    HDC dc = CreateCompatibleDC(screen);
    HBITMAP bitmap = CreateCompatibleBitmap(screen, client.right, client.bottom);
    HGDIOBJ old = SelectObject(dc, bitmap), font = SelectObject(dc, mono);
    paint(dc, client);
    BitBlt(screen, 0, 0, client.right, client.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, font);
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    EndPaint(h, &ps);
}

// ---- input -----------------------------------------------------------------------

static void save_volume(HWND slider) {
    volume = (DWORD)SendMessageW(slider, TBM_GETPOS, 0, 0);
    apply_volume();
    reg_set(L"volume", REG_DWORD, &volume, sizeof volume);
    InvalidateRect(settings, NULL, FALSE);
}

static void on_settings_command(HWND control, int notification) {
    int id = GetDlgCtrlID(control);
    if (id == G_ENABLED && notification == BN_CLICKED) {
        enabled = SendMessageW(control, BM_GETCHECK, 0, 0) == BST_CHECKED;
        reg_set(L"enabled", REG_DWORD, &enabled, sizeof enabled);
    } else if (id == G_PACK && notification == CBN_DROPDOWN) {
        settings_fill_packs(); // a pack may have been added to the folder while the window was open
    } else if (id == G_PACK && notification == CBN_SELCHANGE) {
        int index = (int)SendMessageW(control, CB_GETCURSEL, 0, 0);
        if (index >= 0 && index < list_packs()) command(ID_PACK + index);
    } else {
        return;
    }
    tray(NIM_MODIFY);
    settings_sync();
}

static HMENU online_menu(void) {
    HMENU list = CreatePopupMenu();
    for (int i = 0; i < (int)ARRAYSIZE(online); i++) AppendMenuW(list, MF_STRING, ID_GET + i, online[i].name);
    return list;
}

// The download row drops the list under itself, like the pull-down on macOS. A menu rather than a
// second combo box: there, moving with the arrow keys already chooses, and would start downloads.
static void show_packs(void) {
    HMENU list = online_menu();
    POINT p = {PAD, row_y(R_DOWNLOAD) + ROW_H};
    ClientToScreen(settings, &p);
    int id = TrackPopupMenu(list, TPM_RETURNCMD, p.x, p.y, 0, settings, NULL);
    DestroyMenu(list);
    if (id) command(id);
}

static void click(int x, int y) {
    int row = hit(x, y);
    if (!clickable(row)) return;
    switch (row) {
    case R_CLOSE:
        ShowWindow(settings, SW_HIDE);
        return;
    case R_ABOUT:
        command(ID_ABOUT);
        return;
    case R_ENABLED:
        command(ID_ENABLED);
        break;
    case R_DOWNLOAD:
        if (!downloading) show_packs();
        break;
    case R_OPEN_FOLDER:
        command(ID_FOLDER);
        break;
    case R_UPDATE:
        command(ID_UPDATE);
        break;
    case R_LOGIN:
        command(ID_LOGIN);
        break;
    case R_QUIT:
        command(ID_QUIT);
        break;
    }
    tray(NIM_MODIFY);
    settings_sync();
}

// Black background and white text for the two real controls and for every child window of the
// pack list (its field and its dropdown). Windows asks the parent before painting them.
static HBRUSH control_colors(HDC dc) {
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, FG);
    SetBkColor(dc, BG);
    return bg_brush;
}

static LRESULT CALLBACK on_settings(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_CLOSE) {
        ShowWindow(h, SW_HIDE);
        return 0;
    } else if (m == WM_SHOWWINDOW) {
        if (w) SetTimer(h, TIMER_LOGO, 140, NULL);
        else KillTimer(h, TIMER_LOGO);
        return 0;
    } else if (m == WM_TIMER) {
        if (w == TIMER_LOGO) {
            logo_tick++;
            RECT logo = logo_rect();
            InvalidateRect(h, &logo, FALSE);
        } else if (w == TIMER_SPIN) {
            RECT row = row_rect(R_NOTICE);
            InvalidateRect(h, &row, FALSE);
            if (!downloading) KillTimer(h, TIMER_SPIN);
        }
        return 0;
    } else if (m == WM_ERASEBKGND) {
        return 1; // the whole window is painted in one go, no flicker
    } else if (m == WM_PAINT) {
        on_paint(h);
        return 0;
    } else if (m == WM_HSCROLL && l) { // the trackbar reports here, not through WM_COMMAND
        if (LOWORD(w) == TB_ENDTRACK) save_volume((HWND)l);
        else {
            volume = (DWORD)SendMessageW((HWND)l, TBM_GETPOS, 0, 0);
            apply_volume();
            InvalidateRect(h, NULL, FALSE);
        }
        return 0;
    } else if (m == WM_CTLCOLORSTATIC || m == WM_CTLCOLOREDIT || m == WM_CTLCOLORLISTBOX || m == WM_CTLCOLORBTN)
        return (LRESULT)control_colors((HDC)w);
    else if (m == WM_COMMAND && l) { // l is 0 for menu commands; this window has no menu
        on_settings_command((HWND)l, HIWORD(w));
    }
    else if (m == WM_MOUSEMOVE) {
        int target = hit((int)LOWORD(l), (int)HIWORD(l));
        SetCursor(LoadCursorW(NULL, clickable(target) ? IDC_HAND : IDC_ARROW));
        if (target != hover) {
            hover = target;
            InvalidateRect(h, NULL, FALSE);
            TRACKMOUSEEVENT leave = {.cbSize = sizeof leave, .dwFlags = TME_LEAVE, .hwndTrack = h};
            TrackMouseEvent(&leave);
        }
    } else if (m == WM_MOUSELEAVE) {
        hover = -1;
        InvalidateRect(h, NULL, FALSE);
    } else if (m == WM_LBUTTONDOWN) {
        SetFocus(h);
        if (clickable(hit((int)LOWORD(l), (int)HIWORD(l)))) {
            click((int)LOWORD(l), (int)HIWORD(l));
        } else {
            // The window has no title bar: a press on empty space moves it, as on macOS.
            ReleaseCapture();
            SendMessageW(h, WM_NCLBUTTONDOWN, HTCAPTION, 0);
        }
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

// ---- creation --------------------------------------------------------------------

static HWND add_control(HWND parent, const wchar_t *name, DWORD style, int x, int y, int width, int height, int id,
                        const wchar_t *text) {
    HWND control = CreateWindowExW(0, name, text, WS_CHILD | WS_VISIBLE | style, x, y, width, height, parent,
                                   (HMENU)(INT_PTR)id, GetModuleHandleW(NULL), NULL);
    SendMessageW(control, WM_SETFONT, (WPARAM)mono, MAKELPARAM(TRUE, 0));
    SetWindowTheme(control, L"", L""); // no Windows visual style: the colours below apply instead
    return control;
}

static void create_settings(HINSTANCE instance) {
    INITCOMMONCONTROLSEX controls = {.dwSize = sizeof controls, .dwICC = ICC_BAR_CLASSES};
    InitCommonControlsEx(&controls);
    mono = CreateFontW(-15, 0, 0, 0, FW_REGULAR, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
                       CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FIXED_PITCH | FF_MODERN, L"Consolas");
    mono_bold = CreateFontW(-19, 0, 0, 0, FW_BOLD, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
                            CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FIXED_PITCH | FF_MODERN, L"Consolas");
    bg_brush = CreateSolidBrush(BG);
    WNDCLASSW class = {.style = CS_DBLCLKS, .lpfnWndProc = on_settings, .hInstance = instance,
                       .hIcon = LoadIconW(instance, MAKEINTRESOURCEW(1)), .hbrBackground = bg_brush,
                       .lpszClassName = L"KlackoSettings"};
    RegisterClassW(&class);
    RECT want = {0, 0, WIN_W, row_y(R_QUIT) + ROW_H + PAD};
    settings = CreateWindowExW(0, L"KlackoSettings", APP, WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN, CW_USEDEFAULT,
                               CW_USEDEFAULT, want.right, want.bottom, window, NULL, instance, NULL);
    if (!settings) return;
    // Right of the "volume" label, like the pack list; the percentage is painted in the last 48 px.
    HWND slider = add_control(settings, TRACKBAR_CLASSW, TBS_HORZ | TBS_NOTICKS | WS_TABSTOP, PAD + 120, row_y(R_VOLUME) + 1,
                              WIN_W - 2 * PAD - 120 - 48, ROW_H - 2, G_VOLUME, L"");
    SendMessageW(slider, TBM_SETRANGE, TRUE, MAKELONG(0, 100));
    SendMessageW(slider, TBM_SETTICFREQ, 20, 0);
    // A standard list, not owner-drawn: its dropdown, keyboard and selection are already proven to work.
    add_control(settings, L"COMBOBOX", CBS_DROPDOWNLIST | WS_TABSTOP | WS_VSCROLL, PAD + 120, row_y(R_PACK) - 3,
                WIN_W - 2 * PAD - 120, 200, G_PACK, L"");
}

// ---- tray -----------------------------------------------------------------------

static void tray(DWORD message) {
    NOTIFYICONDATAW icon = {.cbSize = sizeof icon, .hWnd = window, .uID = 1,
                            .uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP, .uCallbackMessage = WM_TRAY,
                            .hIcon = LoadIconW(GetModuleHandleW(NULL), MAKEINTRESOURCEW(1))};
    wcscpy(icon.szTip, downloading ? L"Klacko: downloading sounds" : !enabled ? L"Klacko: off"
                       : ngeneric ? L"Klacko: on" : L"Klacko: no sound pack");
    Shell_NotifyIconW(message, &icon);
}

static void show_menu(void) {
    HMENU menu = CreatePopupMenu(), volumes = CreatePopupMenu(), list = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING | (enabled ? MF_CHECKED : 0), ID_ENABLED, L"Typing sound");
    for (int v = 20; v <= 100; v += 20) {
        wchar_t label[8];
        swprintf(label, 8, L"%d%%", v);
        AppendMenuW(volumes, MF_STRING | ((int)volume == v ? MF_CHECKED : 0), ID_VOLUME + v, label);
    }
    AppendMenuW(menu, MF_POPUP, (UINT_PTR)volumes, L"Volume");
    int n = list_packs();
    for (int i = 0; i < n; i++) {
        wchar_t title[64];
        pack_title(packnames[i], title);
        AppendMenuW(list, MF_STRING, ID_PACK + i, title);
    }
    AppendMenuW(menu, MF_POPUP | (n ? 0 : MF_GRAYED), (UINT_PTR)list, L"Sound pack");
    AppendMenuW(menu, MF_STRING, ID_SETTINGS, L"Settings...");
    AppendMenuW(menu, MF_POPUP | (downloading ? MF_GRAYED : 0), (UINT_PTR)online_menu(), L"Download a pack");
    AppendMenuW(menu, MF_STRING, ID_FOLDER, L"Open sounds folder");
    AppendMenuW(menu, MF_SEPARATOR, 0, NULL);
    AppendMenuW(menu, MF_STRING | (updating ? MF_GRAYED : 0), ID_UPDATE, L"Check for updates");
    AppendMenuW(menu, MF_STRING, ID_ABOUT, L"About Klacko");
    AppendMenuW(menu, MF_STRING, ID_QUIT, L"Quit");
    POINT p;
    GetCursorPos(&p);
    SetForegroundWindow(window); // otherwise the menu does not close on an outside click
    TrackPopupMenu(menu, TPM_RIGHTBUTTON, p.x, p.y, 0, window, NULL);
    DestroyMenu(menu);
}

static void command(int id) {
    if (id == ID_ENABLED) {
        enabled = !enabled;
        reg_set(L"enabled", REG_DWORD, &enabled, sizeof enabled);
    } else if (id > ID_VOLUME && id <= ID_VOLUME + 100) {
        volume = id - ID_VOLUME;
        apply_volume();
        reg_set(L"volume", REG_DWORD, &volume, sizeof volume);
    } else if (id >= ID_PACK && id < ID_PACK + 50) {
        const wchar_t *name = packnames[id - ID_PACK];
        reg_set(L"pack", REG_SZ, name, (DWORD)((wcslen(name) + 1) * sizeof *name));
        reload();
    } else if (id == ID_SETTINGS) {
        open_settings();
        return;
    } else if (id >= ID_GET && id < ID_GET + (int)ARRAYSIZE(online)) {
        if (downloading) return;
        open_settings(); // the progress and the result are shown there
        say(L"downloading %ls...", online[id - ID_GET].name);
        start_download(id - ID_GET);
        if (settings) SetTimer(settings, TIMER_SPIN, 120, NULL);
    } else if (id == ID_LOGIN) {
        bool on = !starts_at_login();
        DWORD value = on;
        reg_set(L"login", REG_DWORD, &value, sizeof value);
        if (on) RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED_KEY, APP);
        write_login(on);
    } else if (id == ID_FOLDER) {
        ShellExecuteW(NULL, L"open", packs, NULL, NULL, SW_SHOWNORMAL);
    } else if (id == ID_UPDATE) { // install what is already known, else look
        open_settings();
        if (newest[0]) {
            offer_update();
        } else {
            say(L"%ls", L"checking for updates...");
            start_update_thread(check, true);
        }
    } else if (id == ID_ABOUT) {
        MessageBoxW(window,
                    L"Klacko " TEXT_OF(VERSION) L"\nmade by leotawee\n\n"
                    L"sounds: Monkeytype (GPL-3.0)\nnk creams recorded by Glarses\n"
                    L"not affiliated with Monkeytype\n\n"
                    L"made for fun, with no harmful intent.\nyour keys are never stored or sent.\n\n"
                    L"want something removed?\ncontact@meo.in.th",
                    L"About Klacko", MB_ICONINFORMATION);
    } else if (id == ID_QUIT) {
        DestroyWindow(window);
        return;
    }
    tray(NIM_MODIFY);
    settings_sync(); // the tray menu changes the same values
}

static LRESULT CALLBACK on_message(HWND h, UINT m, WPARAM w, LPARAM l) {
    static UINT taskbar_created;
    if (m == WM_CREATE) taskbar_created = RegisterWindowMessageW(L"TaskbarCreated");
    else if (m == WM_TRAY && LOWORD(l) == WM_RBUTTONUP) show_menu();
    else if (m == WM_TRAY && LOWORD(l) == WM_LBUTTONUP) open_settings();
    else if (m == WM_COMMAND) command(LOWORD(w));
    else if (m == WM_TIMER && w == TIMER_UPDATES) {
        SetTimer(h, TIMER_UPDATES, 24 * 60 * 60 * 1000, NULL); // the first one fires early
        start_update_thread(check, false);
    } else if (m == WM_CHECKED) {
        static char announced[32];
        updating = false;
        strcpy(newest, found);
        if (newest[0]) {
            wchar_t version[32];
            swprintf(version, 32, L"%hs", newest);
            say(L"version %ls is available", version);
        } else if (l) {
            say(L"%ls", w ? L"you have the latest version" : L"could not check for updates");
        }
        settings_sync();
        if (newest[0] && (l || strcmp(announced, newest))) { // once per version unless asked
            strcpy(announced, newest);
            offer_update();
        }
    } else if (m == WM_FETCHED) {
        updating = false;
        settings_sync();
        if (w) run_installer();
        else {
            say(L"%ls", L"could not install the update");
            if (MessageBoxW(settings ? settings : h,
                            L"The update could not be installed.\n\nOpen the downloads page to install it yourself?",
                            APP, MB_YESNO | MB_ICONWARNING) == IDYES)
                ShellExecuteW(NULL, L"open", L"https://github.com" REPO L"/releases/latest", NULL, NULL, SW_SHOWNORMAL);
        }
    }
    else if (m == WM_PACK_DONE) {
        downloading = false;
        if (w) { // use what was just asked for
            wchar_t name[64];
            pack_folder((int)l, name);
            reg_set(L"pack", REG_SZ, name, (DWORD)((wcslen(name) + 1) * sizeof *name));
        }
        if (w && reload()) {
            wchar_t line[64];
            swprintf(line, 64, L"got %u: %ls", (unsigned)w, online[l].name);
            say(L"%ls", line);
        } else {
            say(w ? L"cannot play %ls" : L"could not download %ls", online[l].name);
        }
        tray(NIM_MODIFY);
        settings_sync();
        settings_fill_packs();
    } else if (m == WM_AUDIO_LOST) {
        audio_close();
        settings_sync();
    } else if (m == WM_SHOW) {
        open_settings();
    } else if (m == WM_TIMER && w == TIMER_RETRY) {
        // As the macOS app does every second: an audio device that appeared, or a pack that was
        // copied into the folder, is picked up without a restart.
        wchar_t now[128] = L"";
        if (enabled && ngeneric) default_device(now);
        if (ngeneric && audio && now[0] && wcscmp(now, device)) audio_close(); // switched outputs
        if (enabled && !downloading && ngeneric && !audio) { // the sounds are loaded already
            if (audio_open()) settings_sync();
            else audio_close();
        } else if (enabled && !downloading && !ngeneric && list_packs() > 0) {
            if (reload()) {
                tray(NIM_MODIFY);
                settings_fill_packs();
            }
            settings_sync();
        }
    } else if (m == WM_DESTROY) {
        tray(NIM_DELETE);
        if (settings) DestroyWindow(settings);
        PostQuitMessage(0);
    } else if (taskbar_created && m == taskbar_created) tray(NIM_ADD); // Explorer restarted
    else return DefWindowProcW(h, m, w, l);
    return 0;
}

// Ends the process without tearing XAudio2 down: releasing it, or letting it unload while its
// threads run, now and then never returns (seen in a Windows 11 VM), and a Klacko stuck there
// keeps a new one from starting. Nothing is left to save: settings are written as they change.
static _Noreturn void leave(int code) {
    TerminateProcess(GetCurrentProcess(), (UINT)code);
    for (;;) Sleep(INFINITE); // TerminateProcess of oneself does not come back
}

static int selftest(void) {
    if (!reload()) return 1;
    int played = 0;
    for (int i = 0; i < nsounds; i++) played += play(i);
    Sleep(2000);
    bool done = played == (nsounds < VOICES ? nsounds : VOICES);
    for (int v = 0; v < VOICES; v++) done = done && !queued(v);
    leave(done ? 0 : 1);
}

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE previous, PWSTR args, int show) {
    (void)previous; (void)show;
    wchar_t appdata[MAX_PATH];
    DWORD n = GetEnvironmentVariableW(L"APPDATA", appdata, MAX_PATH);
    if (!n || n >= MAX_PATH - 80) return 1;
    swprintf(packs, MAX_PATH, L"%ls\\thock", appdata);
    CreateDirectoryW(packs, NULL);
    wcscat(packs, L"\\packs");
    CreateDirectoryW(packs, NULL);
    CoInitializeEx(NULL, COINIT_MULTITHREADED);
    enabled = reg_dword(L"enabled", 1) != 0;
    volume = reg_dword(L"volume", 40);
    if (volume > 100) volume = 100;
    if (!wcscmp(args, L"-t")) return selftest();

    CreateMutexW(NULL, FALSE, L"Local\\thock");
    bool at_login = !wcscmp(args, L"-login");
    if (GetLastError() == ERROR_ALREADY_EXISTS) { // opened again: show the running copy's Settings
        HWND other = FindWindowW(APP, NULL);
        if (other && !at_login) {
            AllowSetForegroundWindow(ASFW_ANY);
            PostMessageW(other, WM_SHOW, 0, 0);
        }
        return 0;
    }
    WNDCLASSW class = {.lpfnWndProc = on_message, .hInstance = instance, .lpszClassName = APP};
    RegisterClassW(&class);
    window = CreateWindowExW(0, APP, APP, WS_OVERLAPPED, 0, 0, 0, 0, NULL, NULL, instance, NULL);
    if (!window) return 1;
    create_settings(instance);
    bool ready = reload();
    hook = SetWindowsHookExW(WH_KEYBOARD_LL, on_key, instance, 0);
    if (!hook) {
        MessageBoxW(window, L"Windows refused the keyboard hook.", APP, MB_ICONERROR);
        return 1;
    }
    tray(NIM_ADD);
    if (!ready && !list_packs() &&
        MessageBoxW(window, L"Download the default sound pack (nk creams) from Monkeytype on GitHub?",
                    APP, MB_YESNO | MB_ICONQUESTION) == IDYES) {
        command(ID_GET + DEFAULT_PACK);
    }
    // At login Klacko stays in the tray, unless something needs doing or it is a new version.
    wchar_t last[32] = L"";
    DWORD last_size = sizeof last;
    RegGetValueW(HKEY_CURRENT_USER, KEY, L"lastVersion", RRF_RT_REG_SZ, NULL, last, &last_size);
    bool fresh = wcscmp(last, TEXT_OF(VERSION));
    if (fresh) reg_set(L"lastVersion", REG_SZ, TEXT_OF(VERSION), sizeof TEXT_OF(VERSION));
    if (!at_login || !ready || fresh) open_settings();
    if (installed()) {
        // Up to 0.1.11 the start-up entry was named ThocKey; drop it and write the new name.
        // The user's choice lives in Software\thock "login", which stays untouched.
        RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, L"ThocKey");
        RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED_KEY, L"ThocKey");
        write_login(reg_dword(L"login", 1) != 0); // on unless switched off, as on macOS
        SetTimer(window, TIMER_UPDATES, 10000, NULL);
    }
    SetTimer(window, TIMER_RETRY, 3000, NULL);
    MSG message;
    while (GetMessageW(&message, NULL, 0, 0) > 0) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    if (settings) DestroyWindow(settings);
    UnhookWindowsHookEx(hook);
    leave(0);
}
