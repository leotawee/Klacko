// ThocKey for Windows x64: a tray icon that plays a sound for every key press.
// The low-level hook only looks at which key went down; nothing is stored or sent.
//
// Packs: %APPDATA%\thock\packs\<name>\*.wav (same naming rules as the macOS app).
// Settings: HKCU\Software\thock (enabled, volume 0..100, pack).
// thock.exe -t : load the pack, play every sound, exit 0 when all of them finished.
#define COBJMACROS
#include <windows.h>
#include <shellapi.h>
#include <winhttp.h>
#include <commctrl.h>
#include <xaudio2.h>
#include <wchar.h>
#include "../src/wav.h"

#define APP L"ThocKey"
#define KEY L"Software\\thock"
#define SOUNDS_HOST L"raw.githubusercontent.com"
// Monkeytype's GPL-3.0 repository, pinned to one commit (same as the macOS app).
#define SOUNDS_PATH L"/monkeytypegame/monkeytype/b03a2876651ae88743037329418e94128a29a317/frontend/static/sounds/click4/"
#define MAX_SOUNDS 32
#define VOICES 16
#define WM_TRAY (WM_APP + 1)
#define WM_PACK_DONE (WM_APP + 2)

enum { ID_ENABLED = 1, ID_FOLDER, ID_DOWNLOAD, ID_SETTINGS, ID_ABOUT, ID_QUIT, ID_VOLUME = 100, ID_PACK = 300 }; // volume ids run up to ID_VOLUME + 100
enum { G_STATUS = 1, G_ENABLED, G_VOLUME, G_PACK, G_DOWNLOAD, G_OPEN_FOLDER, G_ABOUT, G_QUIT };

static const struct { DWORD vk; const char *name; bool modifier; } specials[] = {
    {VK_RETURN, "return", false},  {VK_TAB, "tab", false},        {VK_SPACE, "space", false},
    {VK_BACK, "delete", false},    {VK_ESCAPE, "escape", false},  {VK_LEFT, "left", false},
    {VK_RIGHT, "right", false},    {VK_UP, "up", false},          {VK_DOWN, "down", false},
    {VK_LSHIFT, "shift", true},    {VK_RSHIFT, "shift", true},    {VK_LCONTROL, "control", true},
    {VK_RCONTROL, "control", true}, {VK_LMENU, "option", true},   {VK_RMENU, "option", true},
    {VK_LWIN, "command", true},    {VK_RWIN, "command", true},    {VK_CAPITAL, "capslock", true},
};

typedef struct { char name[64]; bool special; float *pcm; size_t frames; unsigned rate; } Sound;

static Sound sounds[MAX_SOUNDS];
static int nsounds, generic[MAX_SOUNDS], ngeneric;
static IXAudio2 *audio;
static IXAudio2MasteringVoice *master;
static IXAudio2SourceVoice *voices[VOICES];
static HHOOK hook;
static HWND window, settings;
static wchar_t packs[MAX_PATH], packnames[50][64];
static DWORD enabled = 1, volume = 40;
static bool down[256], downloading;
static void command(int id);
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

static bool audio_open(void) {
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
        return SUCCEEDED(IXAudio2SourceVoice_SubmitSourceBuffer(voices[v], &buffer, NULL));
    }
    return false; // all voices busy: drop rather than lag behind the fingers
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

static int list_packs(void) {
    wchar_t pattern[MAX_PATH];
    WIN32_FIND_DATAW found;
    int n = 0;
    swprintf(pattern, MAX_PATH, L"%ls\\*", packs);
    HANDLE h = FindFirstFileW(pattern, &found);
    if (h == INVALID_HANDLE_VALUE) return 0;
    do
        if ((found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) && found.cFileName[0] != L'.' &&
            !wcsstr(found.cFileName, L".part") && wcslen(found.cFileName) < 64 && n < 50)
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

// ---- default pack download ------------------------------------------------------

// HTTP status of GET SOUNDS_PATH/<n>.wav with the body in buf; 0 on any transport error.
static DWORD fetch(HINTERNET connection, int n, BYTE *buf, DWORD cap, DWORD *len) {
    wchar_t path[256];
    swprintf(path, 256, L"%ls%d.wav", SOUNDS_PATH, n);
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

// All or nothing: files land in a ".part" folder that is renamed once 404 ends the pack.
static DWORD WINAPI download(void *unused) {
    (void)unused;
    enum { CAP = 4 << 20 };
    BYTE *buf = malloc(CAP);
    HINTERNET session = WinHttpOpen(APP, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, NULL, NULL, 0);
    if (session) WinHttpSetTimeouts(session, 15000, 15000, 15000, 15000);
    HINTERNET connection = session ? WinHttpConnect(session, SOUNDS_HOST, INTERNET_DEFAULT_HTTPS_PORT, 0) : NULL;
    wchar_t part[MAX_PATH], done[MAX_PATH], file[MAX_PATH];
    swprintf(done, MAX_PATH, L"%ls\\click4-nk-creams", packs);
    swprintf(part, MAX_PATH, L"%ls.part", done);
    CreateDirectoryW(part, NULL);

    int count = 0;
    DWORD len = 0, status = 0;
    while (buf && connection && count < MAX_SOUNDS) {
        status = fetch(connection, count + 1, buf, CAP, &len);
        if (status != 200 || len < 44 || memcmp(buf, "RIFF", 4)) break;
        swprintf(file, MAX_PATH, L"%ls\\%d.wav", part, count + 1);
        FILE *f = _wfopen(file, L"wb");
        bool wrote = f && fwrite(buf, 1, len, f) == len;
        if (f && fclose(f)) wrote = false;
        if (!wrote) { status = 0; break; }
        count++;
    }
    bool ok = status == 404 && count && MoveFileW(part, done);
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    free(buf);
    PostMessageW(window, WM_PACK_DONE, ok, 0);
    return 0;
}

static void start_download(void) {
    if (downloading) return;
    HANDLE thread = CreateThread(NULL, 0, download, NULL, 0, NULL);
    if (thread) {
        downloading = true;
        CloseHandle(thread);
    }
}

// ---- keys -----------------------------------------------------------------------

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
    if (!modifier && ngeneric) play(generic[GetTickCount64() * 2654435761u % (unsigned)ngeneric]);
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

// Standard Win32 controls, one row each. Shown on start and by a left-click on the tray icon;
// closing it only hides it, the tray icon stays. Every action goes through command().
static void settings_sync(void) {
    if (!settings) return;
    SendMessageW(GetDlgItem(settings, G_STATUS), WM_SETTEXT, 0,
                (LPARAM)(!enabled      ? L"off"
                         : !ngeneric   ? L"no sound pack"
                         : downloading ? L"downloading sounds..."
                                       : L"running"));
    SendMessageW(GetDlgItem(settings, G_ENABLED), BM_SETCHECK, enabled ? BST_CHECKED : 0, 0);
    SendMessageW(GetDlgItem(settings, G_VOLUME), TBM_SETPOS, TRUE, volume);
    EnableWindow(GetDlgItem(settings, G_DOWNLOAD), !ngeneric && !downloading);
}

// Only when the packs on disk may have changed (window opened, download finished): rebuilding it on
// every notification would reselect the saved pack while the user is still choosing.
static void settings_fill_packs(void) {
    if (!settings) return;
    HWND list = GetDlgItem(settings, G_PACK);
    SendMessageW(list, CB_RESETCONTENT, 0, 0);
    wchar_t wanted[64] = L"";
    DWORD size = sizeof wanted;
    RegGetValueW(HKEY_CURRENT_USER, KEY, L"pack", RRF_RT_REG_SZ, NULL, wanted, &size);
    int n = list_packs(), selected = 0;
    for (int i = 0; i < n; i++) {
        SendMessageW(list, CB_ADDSTRING, 0, (LPARAM)packnames[i]);
        if (!wcscmp(packnames[i], wanted)) selected = i;
    }
    SendMessageW(list, CB_SETCURSEL, n ? selected : -1, 0);
}

static void open_settings(void) {
    if (!settings) return;
    settings_fill_packs();
    settings_sync();
    ShowWindow(settings, SW_SHOW);
    SetForegroundWindow(settings);
}

static void save_volume(HWND slider) {
    volume = (DWORD)SendMessageW(slider, TBM_GETPOS, 0, 0);
    reg_set(L"volume", REG_DWORD, &volume, sizeof volume);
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
    } else if (id == G_DOWNLOAD || id == G_OPEN_FOLDER || id == G_ABOUT || id == G_QUIT) {
        if (notification != BN_CLICKED) return;
        command(id == G_DOWNLOAD ? ID_DOWNLOAD : id == G_OPEN_FOLDER ? ID_FOLDER : id == G_ABOUT ? ID_ABOUT : ID_QUIT);
    } else {
        return;
    }
    tray(NIM_MODIFY);
    settings_sync();
}

static LRESULT CALLBACK on_settings(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_CLOSE) {
        ShowWindow(h, SW_HIDE);
        return 0;
    } else if (m == WM_HSCROLL && l) { // the trackbar reports here, not through WM_COMMAND
        if (LOWORD(w) == TB_ENDTRACK) save_volume((HWND)l);
        return 0;
    } else if (m == WM_COMMAND && l) // l is 0 for menu commands; this window has no menu
        on_settings_command((HWND)l, HIWORD(w));
    return DefWindowProcW(h, m, w, l);
}

static HWND add_control(HWND parent, const wchar_t *name, DWORD style, int x, int y, int width, int height, int id,
                        const wchar_t *text) {
    HWND control = CreateWindowExW(0, name, text, WS_CHILD | WS_VISIBLE | style, x, y, width, height, parent,
                                   (HMENU)(INT_PTR)id, GetModuleHandleW(NULL), NULL);
    SendMessageW(control, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), MAKELPARAM(TRUE, 0));
    return control;
}

static void create_settings(HINSTANCE instance) {
    INITCOMMONCONTROLSEX controls = {.dwSize = sizeof controls, .dwICC = ICC_BAR_CLASSES};
    InitCommonControlsEx(&controls);
    WNDCLASSW class = {.lpfnWndProc = on_settings, .hInstance = instance, .hIcon = LoadIconW(instance, MAKEINTRESOURCEW(1)),
                       .hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1), .lpszClassName = L"ThocKeySettings"};
    RegisterClassW(&class);
    settings = CreateWindowExW(0, L"ThocKeySettings", APP, WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
                               CW_USEDEFAULT, CW_USEDEFAULT, 356, 318, window, NULL, instance, NULL);
    if (!settings) return;
    add_control(settings, L"STATIC", SS_LEFT, 12, 12, 316, 18, G_STATUS, L"");
    add_control(settings, L"BUTTON", BS_AUTOCHECKBOX | WS_TABSTOP, 12, 40, 316, 22, G_ENABLED, L"Play typing sound");
    add_control(settings, L"STATIC", SS_LEFT, 12, 72, 316, 18, 0, L"Volume");
    HWND slider = add_control(settings, TRACKBAR_CLASSW, TBS_HORZ | TBS_AUTOTICKS | WS_TABSTOP, 12, 90, 316, 30, G_VOLUME, L"");
    SendMessageW(slider, TBM_SETRANGE, TRUE, MAKELONG(0, 100));
    SendMessageW(slider, TBM_SETTICFREQ, 20, 0);
    add_control(settings, L"STATIC", SS_LEFT, 12, 132, 100, 18, 0, L"Sound pack");
    add_control(settings, L"COMBOBOX", CBS_DROPDOWNLIST | WS_TABSTOP | WS_VSCROLL, 116, 128, 212, 200, G_PACK, L"");
    add_control(settings, L"BUTTON", BS_PUSHBUTTON | WS_TABSTOP, 12, 162, 316, 28, G_DOWNLOAD, L"Download default sounds");
    add_control(settings, L"BUTTON", BS_PUSHBUTTON | WS_TABSTOP, 12, 198, 316, 28, G_OPEN_FOLDER, L"Open sounds folder");
    add_control(settings, L"BUTTON", BS_PUSHBUTTON | WS_TABSTOP, 12, 234, 152, 28, G_ABOUT, L"About");
    add_control(settings, L"BUTTON", BS_PUSHBUTTON | WS_TABSTOP, 176, 234, 152, 28, G_QUIT, L"Quit ThocKey");
}

// ---- tray -----------------------------------------------------------------------

static void tray(DWORD message) {
    NOTIFYICONDATAW icon = {.cbSize = sizeof icon, .hWnd = window, .uID = 1,
                            .uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP, .uCallbackMessage = WM_TRAY,
                            .hIcon = LoadIconW(GetModuleHandleW(NULL), MAKEINTRESOURCEW(1))};
    wcscpy(icon.szTip, downloading ? L"ThocKey: downloading sounds" : !enabled ? L"ThocKey: off"
                       : ngeneric ? L"ThocKey: on" : L"ThocKey: no sound pack");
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
    for (int i = 0; i < n; i++) AppendMenuW(list, MF_STRING, ID_PACK + i, packnames[i]);
    AppendMenuW(menu, MF_POPUP | (n ? 0 : MF_GRAYED), (UINT_PTR)list, L"Sound pack");
    AppendMenuW(menu, MF_STRING, ID_SETTINGS, L"Settings...");
    if (!ngeneric)
        AppendMenuW(menu, MF_STRING | (downloading ? MF_GRAYED : 0), ID_DOWNLOAD, L"Download default sounds");
    AppendMenuW(menu, MF_STRING, ID_FOLDER, L"Open sounds folder");
    AppendMenuW(menu, MF_SEPARATOR, 0, NULL);
    AppendMenuW(menu, MF_STRING, ID_ABOUT, L"About ThocKey");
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
        reg_set(L"volume", REG_DWORD, &volume, sizeof volume);
    } else if (id >= ID_PACK && id < ID_PACK + 50) {
        const wchar_t *name = packnames[id - ID_PACK];
        reg_set(L"pack", REG_SZ, name, (DWORD)((wcslen(name) + 1) * sizeof *name));
        reload();
    } else if (id == ID_SETTINGS) {
        open_settings();
        return;
    } else if (id == ID_DOWNLOAD) {
        start_download();
    } else if (id == ID_FOLDER) {
        ShellExecuteW(NULL, L"open", packs, NULL, NULL, SW_SHOWNORMAL);
    } else if (id == ID_ABOUT) {
        MessageBoxW(window,
                    L"ThocKey - made by leotawee\n\n"
                    L"Sounds: Monkeytype (GPL-3.0). nk creams recorded by Glarses.\n"
                    L"Not affiliated with Monkeytype.\n\n"
                    L"Made with no harmful intent. Your keys are never stored or sent.\n"
                    L"Removal requests: contact@meo.in.th",
                    L"About ThocKey", MB_ICONINFORMATION);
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
    else if (m == WM_PACK_DONE) {
        downloading = false;
        bool ok = w && reload();
        tray(NIM_MODIFY);
        if (!ok)
            MessageBoxW(settings ? settings : h, L"Could not download the sounds from github.com. Try again from the tray menu.",
                        APP, MB_ICONWARNING);
        settings_sync();
        settings_fill_packs();
    } else if (m == WM_DESTROY) {
        tray(NIM_DELETE);
        if (settings) DestroyWindow(settings);
        PostQuitMessage(0);
    } else if (taskbar_created && m == taskbar_created) tray(NIM_ADD); // Explorer restarted
    else return DefWindowProcW(h, m, w, l);
    return 0;
}

static int selftest(void) {
    if (!reload()) return 1;
    int played = 0;
    for (int i = 0; i < nsounds; i++) played += play(i);
    Sleep(2000);
    for (int v = 0; v < VOICES; v++)
        if (queued(v)) return 1;
    return played == (nsounds < VOICES ? nsounds : VOICES) ? 0 : 1;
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
    if (GetLastError() == ERROR_ALREADY_EXISTS) return 0;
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
        start_download();
        tray(NIM_MODIFY);
    }
    open_settings();
    MSG message;
    while (GetMessageW(&message, NULL, 0, 0) > 0) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    if (settings) DestroyWindow(settings);
    UnhookWindowsHookEx(hook);
    unload();
    return 0;
}
