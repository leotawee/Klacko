#!/bin/sh
# Klacko installer: curl -fsSL https://raw.githubusercontent.com/leotawee/Klacko/main/install.sh | sh
# Usage: install.sh [uninstall]. KLACKO_VERSION=v0.2.0 pins a version.
set -eu

REPO=leotawee/Klacko
# The update key is stored as CryptoKit rawRepresentation (bare 32 bytes). Prepend the fixed
# SubjectPublicKeyInfo DER prefix for Ed25519 so it can be given to openssl as PEM.
PUBKEY_SPKI_B64=${KLACKO_TEST_PUBKEY:-'MCowBQYDK2VwAyEABbJs7ek4Nj+Blqe5zFx9Vcj1rZfHfs8+F8woDgiCIq8='}
# Test-only: lets the functional test point at a local fake release server instead of GitHub.
# Never set this yourself; production installs always use the URL above.
BASE_URL=${KLACKO_TEST_BASE:-https://github.com/$REPO}

say() { printf '%s\n' "$*"; }
die() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

fetch() { # fetch <url> <dest>
    curl -fsSL -o "$2" "$1" || die "download failed: $1"
}

latest_version() { # prints e.g. 0.2.0
    if [ -n "${KLACKO_VERSION:-}" ]; then
        echo "${KLACKO_VERSION#v}"
        return
    fi
    curl -fsSI "$BASE_URL/releases/latest" -o "$tmp/headers" || die "cannot reach $BASE_URL/releases/latest"
    loc=$(sed -n 's/^[Ll]ocation: *//p' "$tmp/headers" | tr -d '\r' | head -n 1)
    [ -n "$loc" ] || die "could not find the latest release"
    echo "${loc##*/tag/}" | sed 's/^v//'
}

pubkey_pem() { # writes the embedded public key as PEM to $tmp/pub.pem
    echo '-----BEGIN PUBLIC KEY-----' > "$tmp/pub.pem"
    printf '%s\n' "$PUBKEY_SPKI_B64" | fold -w 64 >> "$tmp/pub.pem"
    echo '-----END PUBLIC KEY-----' >> "$tmp/pub.pem"
}

# quit_app <name>: ask a macOS app to quit and wait until it has. One with a dialog open refuses,
# and replacing it then would leave the old copy running from a deleted bundle.
quit_app() {
    pgrep -u "$(id -u)" -x "$1" >/dev/null || return 0
    osascript -e "quit app \"$1\"" >/dev/null 2>&1 || true
    tries=0
    while pgrep -u "$(id -u)" -x "$1" >/dev/null; do
        tries=$((tries + 1))
        [ "$tries" -le 20 ] || die "$1 is still running; close its open dialog, quit it and run this again"
        sleep 0.5
    done
}

uninstall() {
    case "$(uname -s)" in
    Darwin)
        quit_app Klacko
        for app in /Applications/Klacko.app "$HOME/Applications/Klacko.app"; do
            if [ -d "$app" ]; then
                rm -rf "$app" || sudo rm -rf "$app"
                say "removed $app"
            fi
        done
        # Keep the bundle id, so the label stays unchanged for existing installs.
        plist="$HOME/Library/LaunchAgents/io.github.vactuzx-dot.thock.menubar.plist"
        if [ -f "$plist" ]; then
            rm -f "$plist"
            say "removed the LaunchAgent"
        fi
        ;;
    Linux)
        if [ -x "$HOME/.local/bin/klacko" ]; then
            "$HOME/.local/bin/klacko" login off >/dev/null 2>&1 || true
            "$HOME/.local/bin/klacko" stop >/dev/null 2>&1 || true
        fi
        rm -f "$HOME/.local/bin/klacko" && say "removed ~/.local/bin/klacko"
        gui="$HOME/.local/bin/klacko-gui"
        desktop="$HOME/.local/share/applications/klacko.desktop"
        icon="$HOME/.local/share/icons/hicolor/256x256/apps/klacko.png"
        # `login off` removes this one, but only while the klacko command is still there.
        autostart="$HOME/.config/autostart/klacko.desktop"
        for f in "$gui" "$desktop" "$icon" "$autostart"; do
            [ -f "$f" ] && rm -f "$f" && say "removed $f"
        done
        if [ -f /usr/local/libexec/klacko-keys ]; then
            sudo rm -f /usr/local/libexec/klacko-keys
            say "removed /usr/local/libexec/klacko-keys"
        fi
        ;;
    esac
}

install_macos() {
    [ "$(uname -m)" = arm64 ] || die "macOS builds are for Apple Silicon (arm64) only"
    major=$(sw_vers -productVersion | cut -d. -f1)
    [ "$major" -ge 13 ] || die "macOS 13 or later is required"
    app_zip="$tmp/Klacko-$ver-macos-arm64.zip"
    fetch "$BASE_URL/releases/download/v$ver/Klacko-$ver-macos-arm64.zip" "$app_zip"
    unzip -q "$app_zip" -d "$tmp/app"
    app=$(find "$tmp/app" -maxdepth 2 -name '*.app' | head -n 1)
    [ -n "$app" ] || die "the zip does not contain an .app bundle"
    # Only a copy signed by the release certificate may be installed.
    codesign --verify --strict -R='certificate leaf = H"800ca0598d6d10b87541287bf0fc16c690eadc17"' "$app" \
        || die "signature check failed; refusing to install"
    dest=/Applications/Klacko.app
    if [ ! -w /Applications ]; then
        mkdir -p "$HOME/Applications"
        dest="$HOME/Applications/Klacko.app"
    fi
    # Copy next to the destination first: the swap below is then two renames on one volume, and a
    # full disk or a refused copy leaves the installed app alone.
    staged="${dest%/*}/.Klacko.app.new"
    old="${dest%/*}/.Klacko.app.old"
    rm -rf "$staged" "$old"
    mv "$app" "$staged" || die "could not copy Klacko to ${dest%/*}"
    # Old copies hold the Accessibility grant and keep the bundle busy; quit them first.
    quit_app Klacko
    quit_app ThocKey
    if [ -d /Applications/ThocKey.app ]; then
        rm -rf /Applications/ThocKey.app || sudo rm -rf /Applications/ThocKey.app
    fi
    if [ -d "$dest" ]; then
        mv "$dest" "$old" || die "could not replace $dest"
    fi
    if ! mv "$staged" "$dest"; then
        [ ! -d "$old" ] || mv "$old" "$dest"
        die "could not install $dest"
    fi
    rm -rf "$old" || sudo rm -rf "$old"
    say "installed $dest"
    open "$dest"
    say "Allow Klacko under System Settings > Privacy & Security > Accessibility if asked."
}

# True when a libasound runtime is usable. ldconfig lives in /sbin and is often off a normal
# user's PATH, so try the usual absolute locations before falling back to the file itself.
libasound_present() {
    for ldconfig in "$(command -v ldconfig 2>/dev/null)" /sbin/ldconfig /usr/sbin/ldconfig; do
        [ -x "$ldconfig" ] || continue
        "$ldconfig" -p 2>/dev/null | grep -q 'libasound\.so' && return 0
    done
    # Multiarch (Debian/Ubuntu), lib64 (Fedora/openSUSE) and plain lib (Arch) layouts.
    for f in /usr/lib/*/libasound.so.2* /usr/lib64/libasound.so.2* /lib/*/libasound.so.2* \
        /lib64/libasound.so.2* /lib/libasound.so.2*; do
        [ -e "$f" ] && return 0
    done
    return 1
}

install_libasound() { # installs the ALSA runtime with the distro package manager; stdin untouched
    say "libasound is missing; installing the ALSA runtime (sudo may ask for your password)"
    if command -v apt-get >/dev/null; then
        # Ubuntu 24.04+/Debian trixie renamed libasound2 to libasound2t64.
        pkg=libasound2
        apt-get install -s "$pkg" >/dev/null 2>&1 || pkg=libasound2t64
        sudo apt-get update </dev/null >/dev/null 2>&1 || true
        sudo apt-get install -y "$pkg" </dev/null
    elif command -v dnf >/dev/null; then
        sudo dnf install -y alsa-lib </dev/null
    elif command -v pacman >/dev/null; then
        sudo pacman -S --needed --noconfirm alsa-lib </dev/null
    elif command -v zypper >/dev/null; then
        sudo zypper --non-interactive install alsa-lib </dev/null
    else
        return 1
    fi
}

install_openssl() { # the verifier itself may be absent on minimal installs; stdin untouched
    if command -v apt-get >/dev/null; then
        sudo apt-get update </dev/null >/dev/null 2>&1 || true
        sudo apt-get install -y openssl </dev/null
    elif command -v dnf >/dev/null; then
        sudo dnf install -y openssl </dev/null
    elif command -v pacman >/dev/null; then
        sudo pacman -S --needed --noconfirm openssl </dev/null
    elif command -v zypper >/dev/null; then
        sudo zypper --non-interactive install openssl </dev/null
    else
        return 1
    fi
}

gtk3_present() {
    for ldconfig in "$(command -v ldconfig 2>/dev/null)" /sbin/ldconfig /usr/sbin/ldconfig; do
        [ -x "$ldconfig" ] || continue
        "$ldconfig" -p 2>/dev/null | grep -q 'libgtk-3\.so' && return 0
    done
    for f in /usr/lib/*/libgtk-3.so.0* /usr/lib64/libgtk-3.so.0* /lib/*/libgtk-3.so.0* \
        /lib64/libgtk-3.so.0* /lib/libgtk-3.so.0*; do
        [ -e "$f" ] && return 0
    done
    return 1
}

install_gtk3() { # the GUI needs the GTK3 runtime; stdin untouched (curl | sh)
    say "GTK3 is missing; installing it (sudo may ask for your password)"
    if command -v apt-get >/dev/null; then
        pkg=libgtk-3-0
        apt-get install -s "$pkg" >/dev/null 2>&1 || pkg=libgtk-3-0t64
        sudo apt-get update </dev/null >/dev/null 2>&1 || true
        sudo apt-get install -y "$pkg" </dev/null
    elif command -v dnf >/dev/null; then
        sudo dnf install -y gtk3 </dev/null
    elif command -v pacman >/dev/null; then
        sudo pacman -S --needed --noconfirm gtk3 </dev/null
    elif command -v zypper >/dev/null; then
        sudo zypper --non-interactive install gtk3 </dev/null
    else
        return 1
    fi
}

install_polkit() { # pkexec for the GUI's sudo prompt; stdin untouched (curl | sh)
    if command -v apt-get >/dev/null; then
        sudo apt-get install -y policykit-1 </dev/null
    elif command -v dnf >/dev/null; then
        sudo dnf install -y polkit </dev/null
    elif command -v pacman >/dev/null; then
        sudo pacman -S --needed --noconfirm polkit </dev/null
    elif command -v zypper >/dev/null; then
        sudo zypper --non-interactive install polkit </dev/null
    else
        return 1
    fi
}

install_linux() {
    case "$(uname -m)" in
    x86_64) arch=x86_64 ;;
    aarch64) arch=aarch64 ;;
    *) die "unsupported architecture: $(uname -m)" ;;
    esac
    # Everything that can refuse the install runs before anything is installed.
    if ! libasound_present && ! install_libasound; then
        die "could not install libasound automatically; install it and re-run: apt-get install libasound2 (or libasound2t64) / dnf install alsa-lib / pacman -S alsa-lib / zypper install alsa-lib"
    fi
    command -v openssl >/dev/null || install_openssl || die "could not install openssl automatically; install it and re-run: apt/dnf/pacman/zypper install openssl"
    command -v openssl >/dev/null || die "openssl is required to verify the download"
    pubkey_pem
    openssl pkey -pubin -in "$tmp/pub.pem" -noout \
        || die "this openssl does not support Ed25519; install a current one (openssl package)"
    fetch "$BASE_URL/releases/download/v$ver/Klacko-$ver-linux-$arch.tar.gz" "$tmp/klacko.tar.gz"
    fetch "$BASE_URL/releases/download/v$ver/Klacko-$ver-linux-$arch.tar.gz.sig" "$tmp/klacko.tar.gz.sig"
    # Refuse anything openssl cannot verify; the signature is raw 64 bytes over the tarball.
    openssl pkeyutl -verify -pubin -inkey "$tmp/pub.pem" -rawin \
        -in "$tmp/klacko.tar.gz" -sigfile "$tmp/klacko.tar.gz.sig" \
        >/dev/null || die "signature check failed; refusing to install"
    tar -xzf "$tmp/klacko.tar.gz" -C "$tmp"
    if [ -f "$tmp/klacko-gui" ] && ! gtk3_present && ! install_gtk3; then
        die "could not install GTK3 automatically; install it and re-run: apt install libgtk-3-0 (or libgtk-3-0t64) / dnf install gtk3 / pacman -S gtk3 / zypper install gtk3"
    fi
    # The helper is the one step that needs sudo: first, so a refusal leaves nothing half installed.
    command -v sudo >/dev/null || die "sudo is required to install the keyboard helper"
    sudo install -d -o root -g root -m 755 /usr/local/libexec
    # Minimal systems and containers may lack the input group a desktop distro always has.
    getent group input >/dev/null || sudo groupadd -r input
    sudo install -o root -g input -m 2755 "$tmp/klacko-keys" /usr/local/libexec/klacko-keys
    say "installed /usr/local/libexec/klacko-keys"
    mkdir -p "$HOME/.local/bin"
    install -m 755 "$tmp/klacko" "$HOME/.local/bin/klacko"
    say "installed ~/.local/bin/klacko"
    # klacko-gui and the icon appeared in 0.2.2; older pinned installs simply stay CLI-only.
    if [ -f "$tmp/klacko-gui" ]; then
        # polkit/pkexec is only needed for the GUI's sudo prompt; nice to have, not worth failing over.
        command -v pkexec >/dev/null || install_polkit || true
        install -m 755 "$tmp/klacko-gui" "$HOME/.local/bin/klacko-gui"
        say "installed ~/.local/bin/klacko-gui"
        icons="$HOME/.local/share/icons/hicolor/256x256/apps"
        apps="$HOME/.local/share/applications"
        mkdir -p "$icons" "$apps"
        if [ -f "$tmp/klacko.png" ]; then
            install -m 644 "$tmp/klacko.png" "$icons/klacko.png"
        fi
        exec_path="$HOME/.local/bin/klacko-gui"
        cat > "$apps/klacko.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Klacko
Exec=$exec_path
Icon=klacko
Categories=Utility;
StartupWMClass=klacko-gui
DESKTOP
        say "installed the applications-menu entry"
    fi
    # macOS and Windows start at login by default; keep Linux on par.
    "$HOME/.local/bin/klacko" login on
    case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) say "WARNING: $HOME/.local/bin is not on your PATH; add it to use klacko directly." ;;
    esac
    say "Start it in the background: klacko start"
    say "Download a sound pack:    klacko download nk-creams"
    if [ -x "$HOME/.local/bin/klacko-gui" ]; then
        say "Open Klacko from your applications menu."
        if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
            nohup "$HOME/.local/bin/klacko-gui" >/dev/null 2>&1 &
            say "Started the Klacko window."
        fi
    fi
}


main() {
    tmp=$(mktemp -d "${TMPDIR:-/tmp}/klacko-install.XXXXXX")
    staged=
    trap 'rm -rf "$tmp" ${staged:+"$staged"}' EXIT INT TERM
    case "${1-}" in
    uninstall) uninstall ;;
    "")
        ver=$(latest_version)
        say "Installing Klacko $ver"
        case "$(uname -s)" in
        Darwin) install_macos ;;
        Linux) install_linux ;;
        *) die "unsupported OS: $(uname -s)" ;;
        esac
        say "Done."
        ;;
    *)
        die "usage: sh install.sh [uninstall]  (KLACKO_VERSION=vX.Y.Z pins a version)"
        ;;
    esac
}

main "${1-}"
