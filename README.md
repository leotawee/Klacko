# Klacko

Monkeytype-style keyboard sounds for every key you type, in any app. Holding a key sounds once; auto-repeat is silent.

On macOS Klacko lives in the menu bar and the Dock; a small settings window turns the sound on or off, sets the volume and picks a sound pack. On Linux it runs as a background command, and `klacko-gui` adds a small GTK3 window when GTK3 is installed.

## Install

macOS (Apple Silicon, macOS 13 or later) and Linux (x86_64 or aarch64), one line:

```sh
curl -fsSL https://raw.githubusercontent.com/leotawee/Klacko/main/install.sh | sh
```

The installer verifies every download against the release signing key before installing anything. Pin a version with `KLACKO_VERSION=v0.2.0 curl -fsSL ... | sh`; remove everything with `sh install.sh uninstall` (the Linux helper needs sudo for that).

### Linux details

Klacko installs a GTK3 window app, `klacko-gui`, into `~/.local/bin` plus a menu entry: after installing, open **Klacko** from your applications menu (the installer launches it right away when you run it from a desktop session). It also installs the command-line engine and a small helper, `klacko-keys`, in `/usr/local/libexec` (it needs sudo once: the helper is setgid `input` so it can read the keyboard without running as root). The installer enables start-at-login, installs the missing ALSA and GTK3 runtimes for you (`libasound2`/`libgtk-3-0` on Debian/Ubuntu, `libasound2t64`/`libgtk-3-0t64` on Ubuntu 24.04+ and Debian trixie, `alsa-lib`/`gtk3` on Fedora and Arch), warns you if `~/.local/bin` is not on your `PATH`, and runs every check before anything is installed.

The commands, for terminals and autostart:

```sh
klacko start             # listen in the background
klacko download          # list the Monkeytype packs; klacko download <name> installs one
klacko packs             # list installed packs; klacko pack <name> selects one
sh install.sh uninstall  # remove everything, including the menu entry
```

## Features

- Works in every app
- Sound packs downloadable from inside the app, or bring your own `.wav` files
- Start at login
- Audio output stops when you stop typing
- Single self-contained binaries; Linux needs ALSA (and GTK3 for `klacko-gui`) at runtime

## Requirements

- macOS 13 or later, Apple Silicon (arm64) — or Linux with ALSA

Versions of macOS older than 27 have not been tested. A Windows x64 version is experimental; see below.

### Windows x64 (experimental)

Download `Klacko-<version>-windows-x64.msi` from [Releases](https://github.com/leotawee/Klacko/releases) and double-click it. It installs for your Windows account without asking for administrator rights, and starts Klacko when it is done. A newer MSI replaces the installed version the same way, and an installed copy offers it itself: it looks at launch and once a day, and **Yes** downloads the signed MSI, installs it and restarts Klacko. To remove Klacko, use **Settings › Apps**; your settings and sound packs stay.

The installer is not code-signed, so SmartScreen warns: choose **More info**, then **Run anyway**.

To build it yourself, cross-compile with mingw-w64 and pack the installer with wixl (`brew install mingw-w64 msitools`):

```sh
make windows    # build/Klacko-<version>-windows-x64.msi
```

It opens a Settings window on start (sound on/off, volume, sound pack, download from the same list of Monkeytype packs as on macOS, sounds folder, start at login, check for updates, about, quit) and keeps an icon in the system tray. Right-click the tray icon for the same menu, left-click it to bring Settings back; closing the window only hides it. Packs are stored in `%APPDATA%\thock\packs\`.

### macOS

Download the `.pkg` or `.zip` from [Releases](https://github.com/leotawee/Klacko/releases), or use the one-line installer above.

- `.pkg`: double-click to install.
- `.zip`: unzip, then drag `Klacko.app` into your Applications folder.

The app is not signed with an Apple Developer ID. If macOS blocks it, open **System Settings › Privacy & Security** and choose **Open Anyway**. Open Klacko, download the default sound pack (`nk creams`), then allow `Klacko` under **System Settings › Privacy & Security › Accessibility**.

#### If macOS still refuses to open it

Downloads are quarantined and Klacko is not notarized. After copying it to Applications, run:

```sh
xattr -dr com.apple.quarantine /Applications/Klacko.app
```

#### Updates

An installed copy checks GitHub at launch and once a day. It asks first: press **Update** to download, install and restart, and Settings opens on the new version. **Check for updates** is in the menu and in Settings. Only releases signed with the developer's key are installed. The Accessibility permission stays across updates.

The installer replaces an old ThocKey installation (it quits ThocKey and removes `/Applications/ThocKey.app` first); re-allow **Klacko** in Accessibility once.

#### No sound

Remove `Klacko` from the Accessibility list with the `−` button, then add it again.

## Usage

On macOS, click the menu bar icon to toggle the sound, change the volume or open **Settings**. The `[i]` button in Settings shows credits and contact details.

## Sound packs

On macOS pick one under **get more** in Settings; packs are stored in `~/Library/Application Support/thock/packs/<pack>/`. On Linux run `klacko download <name>` to install a pack and `klacko pack <name>` to select it; packs are stored in `~/.local/share/klacko/packs/<pack>/`.

Your own files may be PCM 16/32-bit or float32 `.wav`, mono or stereo.

- A file named `space`, `return`, `tab`, `delete`, `escape`, `shift`, `command`, `option`, `control`, `capslock`, `fn`, `left`, `right`, `up` or `down` is bound to that key.
- All other files are played at random for the remaining keys. A pack needs at least one.

## Privacy and Security

Klacko never stores or sends your keystrokes. Network access is limited to GitHub: downloading a sound pack when you ask for one and, in an installed copy, checking for a new release at launch and once a day, then downloading it when you press Update. Those requests contain no typing data.

On Linux, honest limits of `klacko-keys`: it is setgid `input`, so **any program running under your account can run it** and learn the same things it does — when a key is pressed and which keys are the "special" ones (space, enter, backspace, modifiers, arrow keys). It does **not** reveal letters or digits. This is the least privilege that lets an unprivileged listener read the keyboard without running as root; anything on your account already sees your screen and clipboard anyway, but it is worth knowing.

Downloads are Ed25519-signed; the macOS installer also requires the release certificate (`codesign --verify --strict`) and the Linux installer refuses anything `openssl` cannot verify.

## Building from source

Klacko is written in Rust, with a native window on each system (AppKit, Win32, GTK3). The code is one Cargo workspace in `crates/`; `klacko-core` holds what every system shares.

Needs [rustup](https://rustup.rs/) (`rust-toolchain.toml` pins the compiler). macOS also needs the Xcode Command Line Tools. Linux needs ALSA headers (`libasound2-dev`, `alsa-lib-devel` or `alsa-lib`) and, for `klacko-gui`, GTK3 dev files (`libgtk-3-dev` or `gtk3`). Windows builds need `brew install mingw-w64 msitools`.

```sh
make                  # macOS: build/Klacko.app
make install          # macOS: install into ~/Applications and open
make lint test        # macOS: run clippy and the tests (lint also checks the Windows code)
make -C linux         # Linux: klacko, klacko-keys and (with GTK3) klacko-gui in linux/build/
make -C linux install # Linux: into ~/.local/bin, and klacko-keys into /usr/local/libexec
make -C linux test    # Linux: run the tests
make uninstall / make -C linux uninstall
```

Test audio playback on macOS without the Accessibility permission (needs an installed pack):

```sh
build/Klacko.app/Contents/MacOS/Klacko -t
```

## Releasing

GitHub Actions builds every push and publishes a release when a `vX.Y.Z` tag matching `version` in `[workspace.package]` of `Cargo.toml` is pushed. The signing keys are stored once with `sh tools/ci-secrets.sh`, and each release waits for the owner's approval.

## Contributing

Issues and pull requests are welcome.

## Credits

- Made by [leotawee](https://github.com/leotawee).
- Sound packs are downloaded from the [Monkeytype](https://github.com/monkeytypegame/monkeytype) repository (GPL-3.0). This repository does not distribute any audio.
- The `nk creams` recordings are by Glarses ([Monkeytype v1.4.15](https://github.com/monkeytypegame/monkeytype/releases/tag/v1.4.15)).

## Disclaimer

Klacko is not affiliated with or endorsed by Monkeytype. Switch and brand names belong to their owners. It was made with no harmful intent.

## Contact and removal requests

If you own a sound, name or other content used here and want it changed or removed, email [contact@meo.in.th](mailto:contact@meo.in.th).

## License

Klacko's code is released under the [MIT License](LICENSE). Sounds remain under their owners' licenses.
