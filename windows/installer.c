// Windows Installer custom actions for installer.wxs.
#include <windows.h>
#include <msi.h>
#include <msiquery.h>
#include <stdio.h>

// Windows Installer cannot replace or remove a running exe, and ThocKey has no window the user
// could close, so the installer ends it the way the tray menu's Quit does: a close to its window,
// then ThocKey's own cleanup runs.
__declspec(dllexport) UINT WINAPI CloseThocKey(MSIHANDLE install) {
    (void)install;
    HWND window = FindWindowW(L"ThocKey", NULL);
    if (!window) return 0;
    DWORD pid;
    GetWindowThreadProcessId(window, &pid);
    HANDLE process = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, FALSE, pid);
    PostMessageW(window, WM_CLOSE, 0, 0);
    // ThocKey keeps nothing in memory, so a copy that will not exit is ended instead of left to
    // block the installer.
    if (process && WaitForSingleObject(process, 5000) == WAIT_TIMEOUT) TerminateProcess(process, 0);
    if (process) CloseHandle(process);
    return 0;
}

// An uninstalled ThocKey must not stay in the account's start-up list. Not run on upgrades, so
// the choice made in Settings survives them.
__declspec(dllexport) UINT WINAPI ForgetThocKey(MSIHANDLE install) {
    (void)install;
    RegDeleteKeyValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Run", L"ThocKey");
    RegDeleteKeyValueW(HKEY_CURRENT_USER,
                       L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run", L"ThocKey");
    return 0;
}

// Opens the copy that was just installed, as the macOS package's postinstall does.
__declspec(dllexport) UINT WINAPI LaunchThocKey(MSIHANDLE install) {
    wchar_t folder[MAX_PATH - 16], exe[MAX_PATH];
    DWORD size = ARRAYSIZE(folder);
    UINT result = MsiGetPropertyW(install, L"INSTALLFOLDER", folder, &size);
    if (result) return result;
    swprintf(exe, MAX_PATH, L"%lsThocKey.exe", folder);
    STARTUPINFOW startup = {.cb = sizeof startup};
    PROCESS_INFORMATION process;
    if (!CreateProcessW(exe, NULL, NULL, NULL, FALSE, 0, NULL, folder, &startup, &process)) return 1;
    CloseHandle(process.hProcess);
    CloseHandle(process.hThread);
    return 0;
}
