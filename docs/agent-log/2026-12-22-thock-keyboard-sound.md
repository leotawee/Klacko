## [18:40] Thock.app: menu bar icon + Settings, repo ThocKey
- **Action:** new src/ThockApp.swift + Info.plist; rewrote thock.c (prefs, SIGHUP volume, instrumentation removed); daemon renamed `thockd`; installed to ~/Applications/Thock.app; packs moved to thock/packs/click4-nk-creams
- **Why:** user asked for a menu bar icon and settings GUI; engine stays C, UI in Swift/Cocoa (from C it would be all objc_msgSend). Rejected: app as a shell wrapper around launchctl with no UI.
- **Result:** selftest 6/6; UI-scripted uncheck unloads the daemon, recheck loads it and shows "Needs Accessibility permission"
- **Dead ends / bugs:** `Thock` and `thock` are one file on case-insensitive APFS; UserDefaults(suiteName: own bundle id) is nil → SIGTRAP; launchctl is in /bin, not /usr/bin; `done` callback lost in the rewrite; a Finder-launched instance survives `launchctl bootout` and blocks the new one.
- **Lesson:** 📌 GENERAL: a UI that shows state must be tested by driving it — every one of these built cleanly.
- **Remaining:** grant Accessibility to Thock.app/Contents/MacOS/thockd (new path); menu bar volume slider, pack download and SIGHUP volume not exercised.
