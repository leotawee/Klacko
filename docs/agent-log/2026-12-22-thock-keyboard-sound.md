## [17:19] Write thock (C)
- **Action:** created src/thock.c, Makefile
- **Why:** system-wide key-down sound; listen-only CGEventTap + AudioQueue voice pool (8 buffers per sound, no alloc/IO on key press). No third-party dependency.
- **Result:** builds clean with -Wall -Wextra
- **Lesson:** preload every clip into N buffers and enqueue on press = lowest-latency audio in plain C; allocate on the key press and you hear the lag.

## [17:19] First self-test failed
- **Action:** make + thock -t
- **Why:** prove WAV → AudioQueue → callback path without needing Accessibility
- **Result:** FAIL — 2 warnings, "need at least one generic .wav"
- **Lesson:** two real bugs: callback NULL passed to AudioQueueNewOutput (voices never returned to pool), and a non-.wav file made the loader abort the whole directory. Compiler warnings were the first clue — never ship with warnings.

## [17:19] Edge-case pass
- **Action:** rebuilt, tested int16 mono, int32 stereo 48k, float32 stereo, corrupt WAV, empty dir, no Accessibility
- **Result:** exit 0 (N/N played), corrupt WAV rejected at load, no Accessibility → exit 2 with instructions
- **Dead end:** loader first rejected int32 as "not float32"; constraint was unnecessary, removed.
- **Lesson:** 📌 GENERAL: make the parser accept what the platform's own tools (afconvert) emit, not only what you happened to generate.

## [17:19] Install LaunchAgent
- **Action:** make install (io.github.vactuzx-dot.thock, KeepAlive, ThrottleInterval 5)
- **Why:** KeepAlive retries every 5s so the agent comes alive by itself once Accessibility is granted
- **Result:** bootstrapped

## Summary
- Changed: ~/Lab/thock/{src/thock.c,Makefile,thock,docs/agent-log/…}, ~/Library/LaunchAgents/io.github.vactuzx-dot.thock.plist
- Unchanged: everything else
- Remaining: grant Accessibility to ~/Lab/thock/thock; download a Monkeytype sound pack into ~/Library/Application Support/thock/sounds (needs approval — outbound download, GPL-3.0 files); not committed to git
- Key decisions: rejected Mechvibes (Electron, unverified on Apple Silicon); rejected installing anything — plain C
- Top 3 lessons: 1) voice pool for latency 2) warnings are bugs 3) test the audio path without the permission
- Mistakes & dead ends: NULL callback; loader abort on non-wav; over-strict WAV format; afconvert typo FL32

## [17:28] Import Monkeytype "nk creams" sounds
- **Action:** REA capture_browser_scenario (own headless Helium, temp profile) → read repo constants/sounds.ts → curl https://monkeytype.com/sounds/click4/{1..6}.6 wav
- **Why:** user asked for the sound Monkeytype plays; Helium has no debug port so REA launched its own instance instead of touching the user's tabs
- **Result:** 6 wav (16-bit stereo 44.1k) in ~/Library/Application Support/thock/sounds, selftest 6/6, SOURCE.txt records origin + GPL-3.0
- **Dead ends:** REA network capture missed subresources; decoding all base64 bodies into one file corrupted the search (false negatives); main bundle body was never captured — the id→path mapping came from source instead.
- **Lesson:** 📌 GENERAL: when a tool's capture is partial, go to the authoritative source (the code that builds the URL) instead of grepping harder; and never concatenate base64 payloads before decoding.

## [18:40] Thock.app: menu bar icon + Settings, repo ThocKey
- **Action:** new src/ThockApp.swift + Info.plist; rewrote thock.c (prefs, SIGHUP volume, instrumentation removed); daemon renamed `thockd`; installed to ~/Applications/Thock.app; packs moved to thock/packs/click4-nk-creams
- **Why:** user asked for a menu bar icon and settings GUI; engine stays C, UI in Swift/Cocoa (from C it would be all objc_msgSend). Rejected: app as a shell wrapper around launchctl with no UI.
- **Result:** selftest 6/6; UI-scripted uncheck unloads the daemon, recheck loads it and shows "Needs Accessibility permission"
- **Dead ends / bugs:** `Thock` and `thock` are one file on case-insensitive APFS; UserDefaults(suiteName: own bundle id) is nil → SIGTRAP; launchctl is in /bin, not /usr/bin; `done` callback lost in the rewrite; a Finder-launched instance survives `launchctl bootout` and blocks the new one.
- **Lesson:** 📌 GENERAL: a UI that shows state must be tested by driving it — every one of these built cleanly.
- **Remaining:** grant Accessibility to Thock.app/Contents/MacOS/thockd (new path); menu bar volume slider, pack download and SIGHUP volume not exercised.
