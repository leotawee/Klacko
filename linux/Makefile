# Klacko for Linux: `make -C linux` builds build/klacko and build/klacko-keys.
# Only build dependency beyond a C compiler: ALSA headers (libasound2-dev / alsa-lib).
# VERSION is read from the top-level Makefile so a single bump moves every platform.
VERSION := $(shell sed -n 's/^VERSION := //p' ../Makefile)
CC      ?= cc
CFLAGS  := -O2 -Wall -Wextra -DVERSION='"$(VERSION)"'
ED25519 := ../third_party/monocypher/monocypher.c ../third_party/monocypher/monocypher-ed25519.c
HELPER  := /usr/local/libexec/klacko-keys
GROUP   := input

.PHONY: all install uninstall test clean
.DEFAULT_GOAL := all

all: build/klacko build/klacko-keys

build:
	mkdir -p build

build/klacko: klacko.c keys.h ../src/wav.h ../src/update.h $(ED25519) ../Makefile | build
	$(CC) $(CFLAGS) -o $@ klacko.c $(ED25519) -lasound

build/klacko-keys: keys.c keys.h | build
	$(CC) $(CFLAGS) -o $@ keys.c

# ~/.local/bin for the binary; the helper is the only privileged file (setgid input).
install: all
	install -D -m 755 build/klacko $(HOME)/.local/bin/klacko
	sudo install -o root -g $(GROUP) -m 2755 build/klacko-keys $(HELPER)

uninstall:
	-$(HOME)/.local/bin/klacko stop 2>/dev/null
	rm -f $(HOME)/.config/autostart/klacko.desktop $(HOME)/.local/bin/klacko
	sudo rm -f $(HELPER)

test: | build
	$(CC) -Wall -Wextra -fsanitize=address,undefined -o build/keys_test tests/keys_test.c
	build/keys_test

clean:
	rm -rf build
