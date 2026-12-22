LABEL   := io.github.vactuzx-dot.thock
VERSION := 0.1.0
APP     := Thock.app
BUNDLE  := $(CURDIR)/build/$(APP)
MACOS   := $(BUNDLE)/Contents/MacOS
# The daemon's own bundle, so its Accessibility grant is tied to thockd's signature alone
# (macOS binds a grant to the enclosing bundle; Thock.app installs it beside itself at launch).
DAEMON  := $(BUNDLE)/Contents/Resources/ThockDaemon.app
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

# Signed once per build of thock.c: the Accessibility grant is tied to this signature.
build/thockd: src/thock.c
	mkdir -p build
	clang -O2 -Wall -Wextra -o $@ $< -framework ApplicationServices -framework AudioToolbox -framework CoreFoundation
	codesign --sign - --identifier $(LABEL).daemon $@

build/Thock: src/ThockApp.swift
	mkdir -p build
	swiftc -O -swift-version 5 -framework Cocoa -o $@ $<

# The whole bundle is assembled here, so nothing from an earlier layout can linger in it.
build/.signed: build/thockd build/Thock assets/icon.icns build/Info.plist build/ThockDaemon-Info.plist
	rm -rf $(BUNDLE)/Contents
	mkdir -p $(MACOS) $(BUNDLE)/Contents/Resources $(DAEMON)/Contents/MacOS $(DAEMON)/Contents/Resources
	cp build/Thock $(MACOS)/Thock
	cp assets/icon.icns $(BUNDLE)/Contents/Resources/
	cp build/Info.plist $(BUNDLE)/Contents/
	cp build/thockd $(DAEMON)/Contents/MacOS/thockd
	cp build/ThockDaemon-Info.plist $(DAEMON)/Contents/Info.plist
	cp assets/icon.icns $(DAEMON)/Contents/Resources/
	codesign --force --sign - --identifier $(LABEL).daemon $(DAEMON)
	codesign --force --sign - $(BUNDLE)
	touch $@

# Both Info.plists carry the version, so they are generated from templates.
build/Info.plist build/ThockDaemon-Info.plist: build/%.plist: src/%.plist.in
	sed 's/__VERSION__/$(VERSION)/' $< > $@

# The installer scripts carry the version, so they are generated from the templates.
$(SCRIPTS): build/installer/%: installer/%
	mkdir -p build/installer
	sed 's/__VERSION__/$(VERSION)/' $< > $@
	chmod +x $@

# Dev install: copy the bundle and open it. Thock writes its own LaunchAgents and
# only loads the daemon when sound is enabled, so "sound off" survives a reinstall.
install: all
	launchctl bootout gui/$(UID)/$(LABEL) 2>/dev/null || true
	launchctl bootout gui/$(UID)/$(LABEL).menubar 2>/dev/null || true
	pkill -x Thock || true  # an instance opened from Finder is not launchd's
	pkill -x thockd || true
	rm -rf $(INSTALL)
	cp -R $(BUNDLE) $(INSTALL)
	open $(INSTALL)

uninstall:
	launchctl bootout gui/$(UID)/$(LABEL) 2>/dev/null || true
	launchctl bootout gui/$(UID)/$(LABEL).menubar 2>/dev/null || true
	pkill -x Thock || true
	pkill -x thockd || true
	rm -f $(AGENTS)/$(LABEL).plist $(AGENTS)/$(LABEL).menubar.plist
	rm -rf $(INSTALL) $(HOME)/Applications/ThockDaemon.app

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
