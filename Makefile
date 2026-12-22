LABEL   := io.github.vactuzx-dot.thock
VERSION := 0.1.1
# Must match LSMinimumSystemVersion; without it the build requires the build machine's macOS.
TARGET  := arm64-apple-macos13.0
APP     := Thock.app
BUNDLE  := $(CURDIR)/build/$(APP)
MACOS   := $(BUNDLE)/Contents/MacOS
INSTALL := $(HOME)/Applications/$(APP)
AGENTS  := $(HOME)/Library/LaunchAgents
UID     := $(shell id -u)
PKG     := build/$(APP:.app=-$(VERSION)-macos-arm64.pkg)
ZIP     := build/$(APP:.app=-$(VERSION)-macos-arm64.zip)
SCRIPTS := build/installer/preinstall build/installer/postinstall

.PHONY: all install uninstall clean release

all: build/.signed

assets/icon.icns: tools/icon.swift
	mkdir -p build
	swiftc -O -framework Cocoa -o build/make-icon tools/icon.swift
	build/make-icon assets/icon.iconset
	iconutil -c icns assets/icon.iconset -o assets/icon.icns

# The engine, compiled separately and linked into the app binary.
build/thock.o: src/thock.c src/thock.h
	mkdir -p build
	clang -target $(TARGET) -O2 -Wall -Wextra -c -o $@ $<

build/ThockApp.o: src/ThockApp.swift src/thock.h
	mkdir -p build
	swiftc -target $(TARGET) -O -swift-version 5 -import-objc-header src/thock.h \
	  -framework ApplicationServices -framework AudioToolbox -c -o $@ $<

build/Thock: build/ThockApp.o build/thock.o
	swiftc -target $(TARGET) -framework Cocoa -framework ApplicationServices -framework AudioToolbox \
	  build/ThockApp.o build/thock.o -o $@

# The whole bundle is assembled here, so nothing from an earlier layout can linger in it.
build/.signed: build/Thock assets/icon.icns build/Info.plist
	rm -rf $(BUNDLE)/Contents
	mkdir -p $(MACOS) $(BUNDLE)/Contents/Resources
	cp build/Thock $(MACOS)/Thock
	cp assets/icon.icns $(BUNDLE)/Contents/Resources/
	cp build/Info.plist $(BUNDLE)/Contents/
	codesign --force --sign - $(BUNDLE)
	touch $@

# The Info.plist carries the version, so it is generated from the template.
build/Info.plist: src/Info.plist.in
	sed 's/__VERSION__/$(VERSION)/' $< > $@

# The installer scripts carry the version, so they are generated from the templates.
$(SCRIPTS): build/installer/%: installer/%
	mkdir -p build/installer
	sed 's/__VERSION__/$(VERSION)/' $< > $@
	chmod +x $@

# Dev install: copy the bundle and open it. Thock writes its own menubar LaunchAgent
# and only starts the engine when sound is enabled, so "sound off" survives a reinstall.
install: all
	launchctl bootout gui/$(UID)/$(LABEL).menubar 2>/dev/null || true
	pkill -x Thock || true  # an instance opened from Finder is not launchd's
	rm -rf $(INSTALL)
	cp -R $(BUNDLE) $(INSTALL)
	open $(INSTALL)

uninstall:
	launchctl bootout gui/$(UID)/$(LABEL) 2>/dev/null || true       # legacy daemon agent
	launchctl bootout gui/$(UID)/$(LABEL).menubar 2>/dev/null || true
	pkill -x Thock || true
	pkill -x thockd || true                                         # legacy daemon binary
	rm -f $(AGENTS)/$(LABEL).plist $(AGENTS)/$(LABEL).menubar.plist
	rm -rf $(INSTALL) $(HOME)/Applications/ThockDaemon.app          # legacy daemon bundle

# Release artifacts, Apple Silicon only. The pkg just copies the app and opens it
# (installer/postinstall); the zip is the drag-and-drop equivalent.
release: all $(SCRIPTS)
	rm -rf build/stage $(PKG) $(ZIP)
	mkdir -p build/stage/Applications
	cp -R $(BUNDLE) build/stage/Applications/$(APP)
	pkgbuild --root build/stage --identifier $(LABEL) --version $(VERSION) --install-location / \
	  --scripts build/installer --ownership recommended $(PKG)
	cd build && ditto -c -k --keepParent $(APP) $(notdir $(ZIP))

clean:
	rm -rf build
