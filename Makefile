LABEL   := io.github.vactuzx-dot.thock
APP     := Thock.app
BUNDLE  := $(CURDIR)/build/$(APP)
MACOS   := $(BUNDLE)/Contents/MacOS
INSTALL := $(HOME)/Applications/$(APP)
AGENTS  := $(HOME)/Library/LaunchAgents
UID     := $(shell id -u)

.PHONY: all install uninstall clean

all: build/.signed

$(MACOS)/thockd: src/thock.c
	mkdir -p $(MACOS)
	clang -O2 -Wall -Wextra -o $@ $< -framework ApplicationServices -framework AudioToolbox -framework CoreFoundation

$(MACOS)/Thock: src/ThockApp.swift
	mkdir -p $(MACOS)
	swiftc -O -swift-version 5 -framework Cocoa -o $@ $<

build/.signed: $(MACOS)/thockd $(MACOS)/Thock assets/icon.icns src/Info.plist
	rm -rf $(BUNDLE)/Contents/Resources
	mkdir -p $(BUNDLE)/Contents/Resources
	cp assets/icon.icns $(BUNDLE)/Contents/Resources/
	cp src/Info.plist $(BUNDLE)/Contents/
	codesign --force --sign - --identifier $(LABEL).daemon $(MACOS)/thockd
	codesign --force --sign - $(BUNDLE)
	touch $@

# Two agents: the daemon (event tap + audio) and the menu bar app that drives it.
# The daemon is only bootstrapped when launchd has it enabled, so "sound off" survives reinstall.
install: all
	mkdir -p $(dir $(INSTALL)) $(AGENTS) $(HOME)/Library/Logs
	launchctl bootout gui/$(UID)/$(LABEL) 2>/dev/null || true
	launchctl bootout gui/$(UID)/$(LABEL).menubar 2>/dev/null || true
	pkill -x Thock || true  # an instance opened from Finder is not launchd's
	rm -rf $(INSTALL)
	cp -R $(BUNDLE) $(INSTALL)
	printf '%s\n' \
	  '<?xml version="1.0" encoding="UTF-8"?>' \
	  '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">' \
	  '<plist version="1.0"><dict>' \
	  '<key>Label</key><string>$(LABEL)</string>' \
	  '<key>ProgramArguments</key><array><string>$(INSTALL)/Contents/MacOS/thockd</string></array>' \
	  '<key>RunAtLoad</key><true/>' \
	  '<key>KeepAlive</key><true/>' \
	  '<key>ThrottleInterval</key><integer>5</integer>' \
	  '<key>StandardErrorPath</key><string>$(HOME)/Library/Logs/thock.log</string>' \
	  '</dict></plist>' > $(AGENTS)/$(LABEL).plist
	printf '%s\n' \
	  '<?xml version="1.0" encoding="UTF-8"?>' \
	  '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">' \
	  '<plist version="1.0"><dict>' \
	  '<key>Label</key><string>$(LABEL).menubar</string>' \
	  '<key>ProgramArguments</key><array><string>$(INSTALL)/Contents/MacOS/Thock</string></array>' \
	  '<key>RunAtLoad</key><true/>' \
	  '<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>' \
	  '</dict></plist>' > $(AGENTS)/$(LABEL).menubar.plist
	launchctl bootstrap gui/$(UID) $(AGENTS)/$(LABEL).plist || true
	launchctl bootstrap gui/$(UID) $(AGENTS)/$(LABEL).menubar.plist || open $(INSTALL)

uninstall:
	launchctl bootout gui/$(UID)/$(LABEL) 2>/dev/null || true
	launchctl bootout gui/$(UID)/$(LABEL).menubar 2>/dev/null || true
	pkill -x Thock || true
	rm -f $(AGENTS)/$(LABEL).plist $(AGENTS)/$(LABEL).menubar.plist
	rm -rf $(INSTALL)

clean:
	rm -rf build
