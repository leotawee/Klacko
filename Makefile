LABEL   := io.github.vactuzx-dot.thock
# One version for every platform and crate: [workspace.package] in Cargo.toml.
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
# A stable certificate keeps the Accessibility grant across updates; ad-hoc (-) does not.
SIGN     = $(shell security find-identity -v -p codesigning | grep -q '"Thock Signing"' && echo "Thock Signing" || echo -)
# Homebrew's rustup is keg-only. rust-toolchain.toml pins the compiler, Cargo.lock the crates;
# .cargo/config.toml sets the minimum macOS, which must match LSMinimumSystemVersion.
export PATH := /opt/homebrew/opt/rustup/bin:$(PATH)
CARGO   := cargo build --release --locked --target-dir target
WIN     := x86_64-pc-windows-gnu
APP     := Klacko.app
BUNDLE  := $(CURDIR)/build/$(APP)
MACOS   := $(BUNDLE)/Contents/MacOS
INSTALL := $(HOME)/Applications/$(APP)
AGENTS  := $(HOME)/Library/LaunchAgents
UID     := $(shell id -u)
# Release artifacts.
PKG     := build/Klacko-$(VERSION)-macos-arm64.pkg
ZIP     := build/Klacko-$(VERSION)-macos-arm64.zip
MSI     := build/Klacko-$(VERSION)-windows-x64.msi
SCRIPTS := build/installer/preinstall build/installer/postinstall

.PHONY: all install uninstall clean release test lint windows tools version
.DEFAULT_GOAL := all

version:
	@echo $(VERSION)

MAC_CRATES := -p klacko-core -p klacko-mac-engine -p klacko-mac -p klacko-tools
test:
	cargo test --locked $(MAC_CRATES)

lint:
	cargo fmt --all --check
	cargo clippy --locked --all-targets $(MAC_CRATES) -- -D warnings
	cargo clippy --locked --target $(WIN) -p klacko-win -p klacko-ca -- -D warnings

# The release signing tool.
tools:
	$(CARGO) -p klacko-tools

# Windows x64: cross-compiled (brew install mingw-w64) and packed as an MSI by wixl (brew install
# msitools). Not built by `release`.
windows:
	$(CARGO) --target $(WIN) -p klacko-win -p klacko-ca
	mkdir -p build
	cp target/$(WIN)/release/Klacko.exe build/Klacko.exe
	cp target/$(WIN)/release/klacko_ca.dll build/Klacko-ca.dll
	G_DEBUG=fatal-criticals wixl -a x64 -D Version=$(VERSION) -o $(MSI) windows/installer.wxs
	tools/check-msi.sh $(MSI) $(VERSION) build/Klacko.exe

# The whole bundle is assembled here every time, so nothing from an earlier layout or version can
# linger in it.
all:
	$(CARGO) -p klacko-mac
	rm -rf $(BUNDLE)
	mkdir -p $(MACOS) $(BUNDLE)/Contents/Resources
	cp target/release/Klacko $(MACOS)/Klacko
	cp assets/icon.icns $(BUNDLE)/Contents/Resources/
	sed 's/__VERSION__/$(VERSION)/' installer/Info.plist.in > $(BUNDLE)/Contents/Info.plist
	codesign --force --sign "$(SIGN)" $(BUNDLE)

# The installer scripts carry the version, so they are generated from the templates.
$(SCRIPTS): build/installer/%: installer/% Cargo.toml
	mkdir -p build/installer
	sed 's/__VERSION__/$(VERSION)/' $< > $@
	chmod +x $@

# Dev install: copy the bundle and open it. Klacko writes its own menubar LaunchAgent
# and only starts the engine when sound is enabled, so "sound off" survives a reinstall.
install: all
	launchctl bootout gui/$(UID)/$(LABEL).menubar 2>/dev/null || true
	pkill -x Klacko || true  # an instance opened from Finder is not launchd's
	pkill -x ThocKey || true # the name up to 0.1.11
	pkill -x Thock || true   # the name up to 0.1.4
	rm -rf $(HOME)/Applications/ThocKey.app
	rm -rf $(HOME)/Applications/Thock.app
	rm -rf $(INSTALL)
	cp -R $(BUNDLE) $(INSTALL)
	open $(INSTALL)

uninstall:
	launchctl bootout gui/$(UID)/$(LABEL) 2>/dev/null || true       # legacy daemon agent
	launchctl bootout gui/$(UID)/$(LABEL).menubar 2>/dev/null || true
	pkill -x Klacko || true
	pkill -x ThocKey || true                                        # the name up to 0.1.11
	pkill -x thockd || true                                         # legacy daemon binary
	rm -f $(AGENTS)/$(LABEL).plist $(AGENTS)/$(LABEL).menubar.plist
	rm -rf $(INSTALL) $(HOME)/Applications/ThocKey.app $(HOME)/Applications/ThockDaemon.app # legacy copies/bundle

# Release artifacts, Apple Silicon only. The pkg just copies the app and opens it
# (installer/postinstall); the zip is the drag-and-drop equivalent.
release: all tools $(SCRIPTS)
	@test "$(SIGN)" != "-" || { echo 'release needs a trusted "Thock Signing" certificate' >&2; exit 1; }
	rm -rf build/stage $(PKG) $(ZIP)
	mkdir -p build/stage/Applications
	cp -R $(BUNDLE) build/stage/Applications/$(APP)
	pkgbuild --root build/stage --identifier $(LABEL) --version $(VERSION) --install-location / \
	  --scripts build/installer --ownership recommended $(PKG)
	cd build && ditto -c -k --keepParent $(APP) $(notdir $(ZIP))
	target/release/klacko-tools sign $(ZIP)

clean:
	rm -rf build target
