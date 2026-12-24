.PHONY: build test install
CARGO ?= $(HOME)/.cargo/bin/cargo

build:
	$(CARGO) build --release --locked
	mkdir -p bin
	install -m 755 target/release/dellctl bin/dellctl

test:
	$(CARGO) test --locked
	bash scripts/smoke.sh target/debug/dellctl

install: build
	mkdir -p "$(HOME)/.local/bin"
	install -m 755 bin/dellctl "$(HOME)/.local/bin/dellctl"
