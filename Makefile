LABEL   := io.github.vactuzx-dot.thock
VERSION := 0.2.1
# A stable certificate keeps the Accessibility grant across updates; ad-hoc (-) does not.
SIGN    := $(shell security find-identity -v -p codesigning | grep -q '"Thock Signing"' && echo "Thock Signing" || echo -)
# Must match LSMinimumSystemVersion; without it the build requires the build machine's macOS.
TARGET  := arm64-apple-macos13.0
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

.PHONY: all install uninstall clean release test windows
.DEFAULT_GOAL := all

test:
	mkdir -p build
	cc -Wall -Wextra -Wno-unused-function -fsanitize=address,undefined -o build/wav_test tests/wav_test.c
	build/wav_test
	cc -Wall -Wextra -Wno-unused-function -fsanitize=address,undefined -o build/update_test tests/update_test.c $(ED25519)
	build/update_test

# Windows x64: cross-compiled (brew install mingw-w64) and packed as an MSI by wixl (brew install
# msitools). Not built by `release`.
MINGW := x86_64-w64-mingw32
# Ed25519 for checking update signatures: Monocypher 4.0.2, unchanged (Windows has none built in).
ED25519 := third_party/monocypher/monocypher.c third_party/monocypher/monocypher-ed25519.c
windows: $(MSI)

build/Klacko.exe: windows/thock.c src/update.h $(ED25519) windows/thock.rc windows/thock.ico src/wav.h Makefile
	mkdir -p build
	cd windows && $(MINGW)-windres thock.rc ../build/thock.res.o
	$(MINGW)-gcc -O2 -Wall -Wextra -municode -mwindows -static -s -DVERSION='"$(VERSION)"' -o $@ windows/thock.c $(ED25519) build/thock.res.o \
	  -lxaudio2_8 -lwinhttp -lcomctl32 -luxtheme -lole32 -lshell32 -ladvapi32 -luser32 -lgdi32

# The installer's own code, see windows/installer.c.
build/Klacko-ca.dll: windows/installer.c
	mkdir -p build
	$(MINGW)-gcc -O2 -Wall -Wextra -shared -s -o $@ windows/installer.c -lmsi

# The MSI carries the version, so it too depends on the Makefile (same reason as build/Info.plist).
$(MSI): windows/installer.wxs build/Klacko.exe build/Klacko-ca.dll tools/check-msi.sh Makefile
	G_DEBUG=fatal-criticals wixl -a x64 -D Version=$(VERSION) -o $@ windows/installer.wxs
	tools/check-msi.sh $@ $(VERSION) build/Klacko.exe

all: build/.signed

assets/icon.icns: tools/icon.swift
	mkdir -p build
	swiftc -O -framework Cocoa -o build/make-icon tools/icon.swift
	build/make-icon assets/icon.iconset
	iconutil -c icns assets/icon.iconset -o assets/icon.icns

# The engine, compiled separately and linked into the app binary.
build/thock.o: src/thock.c src/thock.h src/wav.h
	mkdir -p build
	clang -target $(TARGET) -O2 -Wall -Wextra -c -o $@ $<

build/ThockApp.o: src/ThockApp.swift src/thock.h
	mkdir -p build
	swiftc -target $(TARGET) -O -swift-version 5 -import-objc-header src/thock.h \
	  -framework ApplicationServices -framework AudioToolbox -c -o $@ $<

build/Klacko: build/ThockApp.o build/thock.o
	swiftc -target $(TARGET) -framework Cocoa -framework ApplicationServices -framework AudioToolbox \
	  build/ThockApp.o build/thock.o -o $@

# The whole bundle is assembled here, so nothing from an earlier layout can linger in it.
build/.signed: build/Klacko assets/icon.icns build/Info.plist
	rm -rf $(BUNDLE)/Contents
	mkdir -p $(MACOS) $(BUNDLE)/Contents/Resources
	cp build/Klacko $(MACOS)/Klacko
	cp assets/icon.icns $(BUNDLE)/Contents/Resources/
	cp build/Info.plist $(BUNDLE)/Contents/
	codesign --force --sign "$(SIGN)" $(BUNDLE)
	touch $@

# The Info.plist carries the version, so it is generated from the template. It also depends on the
# Makefile: a new VERSION alone must rebuild the app, or a release ships the old number inside.
build/Info.plist: src/Info.plist.in Makefile
	sed 's/__VERSION__/$(VERSION)/' $< > $@

# The installer scripts carry the version, so they are generated from the templates (same reason).
$(SCRIPTS): build/installer/%: installer/% Makefile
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
release: all $(SCRIPTS)
	@test "$(SIGN)" != "-" || { echo 'release needs a trusted "Thock Signing" certificate' >&2; exit 1; }
	codesign --force --sign "$(SIGN)" $(BUNDLE)
	rm -rf build/stage $(PKG) $(ZIP)
	mkdir -p build/stage/Applications
	cp -R $(BUNDLE) build/stage/Applications/$(APP)
	pkgbuild --root build/stage --identifier $(LABEL) --version $(VERSION) --install-location / \
	  --scripts build/installer --ownership recommended $(PKG)
	cd build && ditto -c -k --keepParent $(APP) $(notdir $(ZIP))
	swift tools/update-key.swift sign $(ZIP)

clean:
	rm -rf build
