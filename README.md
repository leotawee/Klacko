# ThocKey

Monkeytype-style keyboard sounds for every key you type, in any macOS app.

ThocKey lives in the menu bar and the Dock. A small settings window turns the sound on or off, sets the volume and picks a sound pack.

## Features

- Works in every app
- Sound packs downloadable from inside the app, or bring your own `.wav` files
- Start at login
- Audio output stops when you stop typing
- One app with no third-party dependencies

## Requirements

- macOS 13 or later
- Apple Silicon (arm64)

Versions of macOS older than 27 have not been tested. A Windows x64 version is experimental; see below.

### Windows x64 (experimental)

Download `ThocKey-<version>-windows-x64.msi` from [Releases](https://github.com/leotawee/ThocKey/releases) and double-click it. It installs for your Windows account without asking for administrator rights, and starts ThocKey when it is done. A newer MSI replaces the installed version the same way, and an installed copy offers it itself: it looks at launch and once a day, and **Yes** downloads the signed MSI, installs it and restarts ThocKey. To remove ThocKey, use **Settings › Apps**; your settings and sound packs stay.

The installer is not code-signed, so SmartScreen warns: choose **More info**, then **Run anyway**.

To build it yourself, cross-compile with mingw-w64 and pack the installer with wixl (`brew install mingw-w64 msitools`):

```sh
make windows    # build/ThocKey-<version>-windows-x64.msi
```

It opens a Settings window on start (sound on/off, volume, sound pack, download from the same list of Monkeytype packs as on macOS, sounds folder, start at login, check for updates, about, quit) and keeps an icon in the system tray. Right-click the tray icon for the same menu, left-click it to bring Settings back; closing the window only hides it. Packs are stored in `%APPDATA%\thock\packs\`.

## Installation

1. Download the `.pkg` or `.zip` from [Releases](https://github.com/leotawee/ThocKey/releases).
   - `.pkg`: double-click to install.
   - `.zip`: unzip, then drag `ThocKey.app` into your Applications folder.
2. The app is not signed with an Apple Developer ID. If macOS blocks it, open **System Settings › Privacy & Security** and choose **Open Anyway**.
3. Open ThocKey and download the default sound pack (`nk creams`).
4. Allow `ThocKey` under **System Settings › Privacy & Security › Accessibility**.

### If macOS still refuses to open it

Downloads are quarantined and ThocKey is not notarized. After copying it to Applications, run:

```sh
xattr -dr com.apple.quarantine /Applications/ThocKey.app
```

### Updates

An installed copy checks GitHub at launch and once a day. It asks first: press **Update** to download, install and restart, and Settings opens on the new version. **Check for updates** is in the menu and in Settings. Only releases signed with the developer's key are installed. The Accessibility permission stays across updates.

### Coming from Thock (0.1.4 or older)

Those versions cannot update themselves to ThocKey. Install the latest `.pkg` once, then allow `ThocKey` in Accessibility.

### No sound

Remove `ThocKey` from the Accessibility list with the `−` button, then add it again.

## Usage

Click the menu bar icon to toggle the sound, change the volume or open **Settings**. The `[i]` button in Settings shows credits and contact details.

## Sound packs

Pick one under **get more** in Settings. Packs are stored in `~/Library/Application Support/thock/packs/<pack>/`.

Your own files may be PCM 16/32-bit or float32 `.wav`, mono or stereo.

- A file named `space`, `return`, `tab`, `delete`, `escape`, `shift`, `command`, `option`, `control`, `capslock`, `fn`, `left`, `right`, `up` or `down` is bound to that key.
- All other files are played at random for the remaining keys. A pack needs at least one.

## Privacy

ThocKey uses a listen-only event tap: it cannot change what you type, and it never stores or sends your keystrokes. Network access is limited to GitHub: downloading a sound pack when you ask for one and, in an installed copy, checking for a new release at launch and once a day, then downloading it when you press Update. Those requests contain no typing data.

## Building from source

Requires the Xcode Command Line Tools.

```sh
make            # build/ThocKey.app
make install    # install into ~/Applications and open
make release    # .pkg and .zip
make uninstall
make clean
```

Test audio playback without the Accessibility permission (needs an installed pack):

```sh
build/ThocKey.app/Contents/MacOS/ThocKey -t
```

## Releasing

GitHub Actions builds every push and publishes a release when a `vX.Y.Z` tag matching `VERSION` in the Makefile is pushed. The signing keys are stored once with `sh tools/ci-secrets.sh`, and each release waits for the owner's approval.

## Contributing

Issues and pull requests are welcome.

## Credits

- Made by [leotawee](https://github.com/leotawee).
- Sound packs are downloaded from the [Monkeytype](https://github.com/monkeytypegame/monkeytype) repository (GPL-3.0). This repository does not distribute any audio.
- The `nk creams` recordings are by Glarses ([Monkeytype v1.4.15](https://github.com/monkeytypegame/monkeytype/releases/tag/v1.4.15)).

## Disclaimer

ThocKey is not affiliated with or endorsed by Monkeytype. Switch and brand names belong to their owners. It was made with no harmful intent.

## Contact and removal requests

If you own a sound, name or other content used here and want it changed or removed, email [contact@meo.in.th](mailto:contact@meo.in.th).

## License

ThocKey's code is released under the [MIT License](LICENSE). Sounds remain under their owners' licenses.
