PREFIX ?= $(HOME)/.local
BINDIR := $(PREFIX)/bin
LIBDIR := $(PREFIX)/lib/untype
DATADIR := $(PREFIX)/share
EXTDIR := $(HOME)/.local/share/gnome-shell/extensions/untype-shell@untype.dev
PROFILE ?= release
CARGO_FLAGS := $(if $(filter release,$(PROFILE)),--release,)
TARGET_DIR := target/$(PROFILE)

.PHONY: dev build release check test test-extension install-local uninstall-local clean

dev:
	cargo build --workspace

build:
	cargo build --workspace $(CARGO_FLAGS)

release:
	cargo build --workspace --release

check:
	cargo clippy --workspace --all-targets

test:
	cargo test --workspace

test-extension:
	cd extensions/untype-shell && test/run-suite.sh

install-local: build
	install -Dm755 $(TARGET_DIR)/untype $(BINDIR)/untype
	install -Dm755 $(TARGET_DIR)/untype-hud $(BINDIR)/untype-hud
	mkdir -p $(LIBDIR)
	@if [ -d crates/untype-core/transcribe-libs ]; then \
		cp -f crates/untype-core/transcribe-libs/* $(LIBDIR)/; \
	fi
	mkdir -p $(DATADIR)/untype/models $(DATADIR)/untype/sounds
	cp -f data/models/* $(DATADIR)/untype/models/
	cp -f data/sounds/* $(DATADIR)/untype/sounds/
	install -Dm644 data/dev.untype.Untype.desktop $(DATADIR)/applications/dev.untype.Untype.desktop
	sed -i 's|^Exec=untype$$|Exec=$(BINDIR)/untype|' $(DATADIR)/applications/dev.untype.Untype.desktop
	install -Dm644 data/dev.untype.Untype.metainfo.xml $(DATADIR)/metainfo/dev.untype.Untype.metainfo.xml
	install -Dm644 data/icons/hicolor/scalable/apps/dev.untype.Untype.svg $(DATADIR)/icons/hicolor/scalable/apps/dev.untype.Untype.svg
	install -Dm644 data/icons/hicolor/symbolic/apps/untype-idle-symbolic.svg $(DATADIR)/icons/hicolor/symbolic/apps/untype-idle-symbolic.svg
	install -Dm644 data/icons/hicolor/symbolic/apps/untype-listening-symbolic.svg $(DATADIR)/icons/hicolor/symbolic/apps/untype-listening-symbolic.svg
	install -Dm644 data/icons/hicolor/symbolic/apps/untype-transcribing-symbolic.svg $(DATADIR)/icons/hicolor/symbolic/apps/untype-transcribing-symbolic.svg
	@command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q $(DATADIR)/applications || true
	@command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t $(DATADIR)/icons/hicolor || true
	mkdir -p $(EXTDIR)
	cp -f extensions/untype-shell/*.js extensions/untype-shell/metadata.json $(EXTDIR)/
	@echo "Installed Untype to $(PREFIX) and GNOME Shell extension to $(EXTDIR)"
	@echo "Enable the extension with: gnome-extensions enable untype-shell@untype.dev"

uninstall-local:
	rm -f $(BINDIR)/untype $(BINDIR)/untype-hud
	rm -rf $(LIBDIR) $(DATADIR)/untype
	rm -f $(DATADIR)/applications/dev.untype.Untype.desktop
	rm -f $(DATADIR)/metainfo/dev.untype.Untype.metainfo.xml
	rm -f $(DATADIR)/icons/hicolor/scalable/apps/dev.untype.Untype.svg
	rm -f $(DATADIR)/icons/hicolor/symbolic/apps/untype-idle-symbolic.svg
	rm -f $(DATADIR)/icons/hicolor/symbolic/apps/untype-listening-symbolic.svg
	rm -f $(DATADIR)/icons/hicolor/symbolic/apps/untype-transcribing-symbolic.svg
	rm -rf $(EXTDIR)

clean:
	cargo clean
