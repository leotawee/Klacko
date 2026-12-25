# Klacko for Linux: `make -C linux` builds build/klacko and build/klacko-keys.
# Needs Rust (rustup) and the ALSA headers (libasound2-dev / alsa-lib); the GUI needs GTK3 dev
# files (libgtk-3-dev / gtk3) and is built only when they exist.
CARGO   := cargo build --release --locked --target-dir ../target
HELPER  := /usr/local/libexec/klacko-keys
GROUP   := input
BIN     := $(HOME)/.local/bin
GTK     := $(shell pkg-config --exists gtk+-3.0 && echo yes)

# The crates to build; klacko-gui joins them when GTK3 is there.
CRATES  := -p klacko-cli -p klacko-keys
BINS    := klacko klacko-keys
ifeq ($(GTK),yes)
CRATES  += -p klacko-gui
BINS    += klacko-gui
else
$(warning note: GTK3 dev files not found (pkg-config gtk+-3.0) - building the CLI without the GUI)
endif

.PHONY: all install uninstall test lint clean
.DEFAULT_GOAL := all

all:
	$(CARGO) $(CRATES)
	mkdir -p build
	cd ../target/release && cp $(BINS) $(CURDIR)/build/

# ~/.local/bin for the binaries; the helper is the only privileged file (setgid input).
install: all
	install -D -m 755 build/klacko $(BIN)/klacko
	sudo install -D -o root -g $(GROUP) -m 2755 build/klacko-keys $(HELPER)
ifeq ($(GTK),yes)
	install -m 755 build/klacko-gui $(BIN)/klacko-gui
	install -D -m 644 klacko.png $(HOME)/.local/share/icons/hicolor/256x256/apps/klacko.png
	install -D -m 644 /dev/null $(HOME)/.local/share/applications/klacko.desktop
	printf '[Desktop Entry]\nType=Application\nName=Klacko\nComment=Keyboard sounds\nExec=$(BIN)/klacko-gui\nIcon=klacko\nStartupWMClass=klacko-gui\nTerminal=false\nCategories=Utility;\n' > $(HOME)/.local/share/applications/klacko.desktop
endif

uninstall:
	-$(BIN)/klacko stop 2>/dev/null
	rm -f $(HOME)/.config/autostart/klacko.desktop $(BIN)/klacko
	rm -f $(HOME)/.local/share/applications/klacko.desktop $(HOME)/.local/share/icons/hicolor/256x256/apps/klacko.png
	rm -f $(BIN)/klacko-gui
	sudo rm -f $(HELPER)

test:
	cargo test --locked -p klacko-core $(CRATES)

lint:
	cargo clippy --locked --all-targets $(CRATES) -- -D warnings

clean:
	rm -rf build
