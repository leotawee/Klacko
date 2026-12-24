# Klacko for Linux: `make -C linux` builds build/klacko and build/klacko-keys.
# Only build dependency beyond a C compiler: ALSA headers (libasound2-dev / alsa-lib);
# the GUI needs GTK3 dev files (libgtk-3-dev / gtk3) and is built only when they exist.
# VERSION is read from the top-level Makefile so a single bump moves every platform.
VERSION := $(shell sed -n 's/^VERSION := //p' ../Makefile)
CC      ?= cc
CFLAGS  := -O2 -Wall -Wextra -DVERSION='"$(VERSION)"'
ED25519 := ../third_party/monocypher/monocypher.c ../third_party/monocypher/monocypher-ed25519.c
HELPER  := /usr/local/libexec/klacko-keys
GROUP   := input
BIN     := $(HOME)/.local/bin
GTK     := $(shell pkg-config --exists gtk+-3.0 && echo yes)

.PHONY: all install uninstall test clean
.DEFAULT_GOAL := all

all: build/klacko build/klacko-keys
ifeq ($(GTK),yes)
all: build/klacko-gui
endif

build:
	mkdir -p build

build/klacko: klacko.c keys.h ../src/wav.h ../src/update.h $(ED25519) ../Makefile | build
	$(CC) $(CFLAGS) -o $@ klacko.c $(ED25519) -lasound

build/klacko-keys: keys.c keys.h | build
	$(CC) $(CFLAGS) -o $@ keys.c

build/klacko-gui: gui.c ../Makefile | build
	$(CC) $(CFLAGS) $$(pkg-config --cflags gtk+-3.0) -o $@ gui.c $$(pkg-config --libs gtk+-3.0)

ifneq ($(GTK),yes)
$(warning note: GTK3 dev files not found (pkg-config gtk+-3.0) - building the CLI without the GUI)
endif

# ~/.local/bin for the binaries; the helper is the only privileged file (setgid input).
install: all
	install -D -m 755 build/klacko $(BIN)/klacko
	sudo install -D -o root -g $(GROUP) -m 2755 build/klacko-keys $(HELPER)
ifeq ($(GTK),yes)
	install -m 755 build/klacko-gui $(BIN)/klacko-gui
	install -D -m 644 ../assets/icon.iconset/icon_256x256.png $(HOME)/.local/share/icons/hicolor/256x256/apps/klacko.png
	install -D -m 644 /dev/null $(HOME)/.local/share/applications/klacko.desktop
	printf '[Desktop Entry]\nType=Application\nName=Klacko\nComment=Keyboard sounds\nExec=$(BIN)/klacko-gui\nIcon=klacko\nStartupWMClass=klacko-gui\nTerminal=false\nCategories=Utility;\n' > $(HOME)/.local/share/applications/klacko.desktop
endif

uninstall:
	-$(BIN)/klacko stop 2>/dev/null
	rm -f $(HOME)/.config/autostart/klacko.desktop $(BIN)/klacko
	rm -f $(HOME)/.local/share/applications/klacko.desktop $(HOME)/.local/share/icons/hicolor/256x256/apps/klacko.png
	rm -f $(BIN)/klacko-gui
	sudo rm -f $(HELPER)

test: | build
	$(CC) -Wall -Wextra -fsanitize=address,undefined -o build/keys_test tests/keys_test.c
	build/keys_test

clean:
	rm -rf build
