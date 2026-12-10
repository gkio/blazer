# Blazer build. `make` builds build/Blazer.app; `make run` launches it;
# `make install` copies it to ~/Applications and starts it at login.

APP_NAME   := Blazer
BUNDLE_ID  ?= dev.blazer.app
VERSION    := $(shell cargo metadata --no-deps --format-version 1 | sed -E 's/.*"version":"([^"]+)".*/\1/')
BUILD      := build
APP        := $(BUILD)/$(APP_NAME).app
RUST_LIB   := target/release/libblazer_ffi.a
FFI_DIR    := app/Sources/BlazerFFI
CORE_DIR   := app/Sources/BlazerCore
INSTALLED    := $(HOME)/Applications/$(APP_NAME).app
LAUNCH_AGENT := $(HOME)/Library/LaunchAgents/$(BUNDLE_ID).plist
# A stable signing identity keeps Accessibility grants across rebuilds;
# ad-hoc signatures change every build and macOS forgets the grant.
SIGN_ID    ?= $(shell security find-identity -v -p codesigning | awk -F'"' '/Apple Development|Developer ID/ {print $$2; exit}')

.PHONY: all core bindings app run install check-dictation test bench lint clean

all: app

core:
	cargo build --release -p blazer-ffi

bindings: core
	cargo run -q --release -p uniffi-bindgen -- generate --library $(RUST_LIB) --language swift --out-dir $(BUILD)/gen
	# Generated files are gitignored, so a fresh clone lacks their folders.
	mkdir -p $(FFI_DIR) $(CORE_DIR)
	cp $(BUILD)/gen/BlazerFFI.h $(FFI_DIR)/BlazerFFI.h
	cp $(BUILD)/gen/BlazerCore.swift $(CORE_DIR)/BlazerCore.swift

app: bindings
	cd app && swift build -c release
	rm -rf $(APP)
	mkdir -p $(APP)/Contents/MacOS $(APP)/Contents/Resources
	cp app/.build/release/$(APP_NAME) app/.build/release/BlazerCalendar $(APP)/Contents/MacOS/
	@# SwiftPM resource bundles (images shipped with the app), if any.
	for bundle in app/.build/release/*.bundle; do [ ! -d "$$bundle" ] || cp -R "$$bundle" $(APP)/Contents/Resources/; done
	sed -e 's/$$(BUNDLE_ID)/$(BUNDLE_ID)/g' -e 's/$$(VERSION)/$(VERSION)/g' app/Resources/Info.plist > $(APP)/Contents/Info.plist
	@# Nested executables are signed before the bundle that contains them.
	codesign --force --sign "$(or $(SIGN_ID),-)" $(APP)/Contents/MacOS/BlazerCalendar
	codesign --force --sign "$(or $(SIGN_ID),-)" $(APP)
	@echo "built $(APP) (signed: $(or $(SIGN_ID),ad-hoc))"

run: app
	@# launchd would restart the installed copy next to this one, and every dictation would paste twice.
	launchctl bootout gui/$$(id -u)/$(BUNDLE_ID) 2>/dev/null || true
	-pkill -x $(APP_NAME)
	open $(APP)

# launchd starts it at login and restarts it if it crashes; Quit Blazer stops
# it until the next login. `make run` takes over until then.
install: app
	launchctl bootout gui/$$(id -u)/$(BUNDLE_ID) 2>/dev/null || true
	-pkill -x $(APP_NAME)
	mkdir -p $(HOME)/Applications $(HOME)/Library/LaunchAgents
	ditto $(APP) $(INSTALLED)
	sed -e 's|$$(BUNDLE_ID)|$(BUNDLE_ID)|g' -e 's|$$(EXECUTABLE)|$(INSTALLED)/Contents/MacOS/$(APP_NAME)|g' app/Resources/LaunchAgent.plist > $(LAUNCH_AGENT)
	launchctl bootstrap gui/$$(id -u) $(LAUNCH_AGENT)

# Transcription, clean-up, edit, snippets, dictionary and history, end to end.
check-dictation: app
	scripts/check-dictation.sh

test:
	cargo test --workspace

bench:
	cargo bench -p blazer-core

lint:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings

clean:
	cargo clean
	rm -rf $(BUILD) app/.build
