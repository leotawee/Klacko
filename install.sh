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

uninstall() {
    case "$(uname -s)" in
    Darwin)
        osascript -e 'quit app "Klacko"' >/dev/null 2>&1 || true
        for app in /Applications/Klacko.app "$HOME/Applications/Klacko.app"; do
            if [ -d "$app" ]; then
                rm -rf "$app" || sudo rm -rf "$app"
                say "removed $app"
            fi
        done
        # Keep the bundle id, so the label stays unchanged for existing installs.
        plist="$HOME/Library/LaunchAgents/io.github.vactuzx-dot.thock.menubar.plist"
        [ -f "$plist" ] && rm -f "$plist" && say "removed the LaunchAgent"
        ;;
    Linux)
        if [ -x "$HOME/.local/bin/klacko" ]; then
            "$HOME/.local/bin/klacko" login off >/dev/null 2>&1 || true
            "$HOME/.local/bin/klacko" stop >/dev/null 2>&1 || true
        fi
        rm -f "$HOME/.local/bin/klacko" && say "removed ~/.local/bin/klacko"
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
    # Old copies hold the Accessibility grant and keep the bundle busy; quit them first.
    osascript -e 'quit app "Klacko"' >/dev/null 2>&1 || true
    osascript -e 'quit app "ThocKey"' >/dev/null 2>&1 || true
    if [ -d /Applications/ThocKey.app ]; then
        rm -rf /Applications/ThocKey.app || sudo rm -rf /Applications/ThocKey.app
    fi
    dest=/Applications/Klacko.app
    if [ ! -w /Applications ]; then
        mkdir -p "$HOME/Applications"
        dest="$HOME/Applications/Klacko.app"
    fi
    rm -rf "$dest"
    mv "$app" "$dest"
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
    mkdir -p "$HOME/.local/bin"
    install -m 755 "$tmp/klacko" "$HOME/.local/bin/klacko"
    say "installed ~/.local/bin/klacko"
    sudo install -d -o root -g root -m 755 /usr/local/libexec
    # Minimal systems and containers may lack the input group a desktop distro always has.
    getent group input >/dev/null || sudo groupadd -r input
    sudo install -o root -g input -m 2755 "$tmp/klacko-keys" /usr/local/libexec/klacko-keys
    say "installed /usr/local/libexec/klacko-keys"
    # macOS and Windows start at login by default; keep Linux on par.
    "$HOME/.local/bin/klacko" login on
    case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) say "WARNING: $HOME/.local/bin is not on your PATH; add it to use klacko directly." ;;
    esac
    say "Start it in the background: klacko start"
    say "Download a sound pack:    klacko download nk-creams"
}


main() {
    tmp=$(mktemp -d "${TMPDIR:-/tmp}/klacko-install.XXXXXX")
    trap 'rm -rf "$tmp"' EXIT INT TERM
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
