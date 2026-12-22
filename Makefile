.PHONY: ci fmt lint build test scan check-figures showcase gallery figures

GRYPE_VERSION := v0.119.0
GRYPE_BIN_DIR := $(CURDIR)/target/tools

# Everything CI checks.
ci: fmt lint build test check-figures

fmt:
	cargo fmt --check

lint:
	cargo clippy --locked --all-targets --all-features -- -D warnings
	cargo clippy --locked --lib --no-default-features -- -D warnings

build:
	cargo build --locked --all-features
	RUSTDOCFLAGS="-D warnings" cargo doc --locked --all-features --no-deps

test:
	cargo test --locked --all-features --lib --tests --examples
	cargo test --locked --all-features --doc

scan:
	@set -e; \
	if command -v grype >/dev/null; then \
		grype=grype; \
	else \
		grype="$(GRYPE_BIN_DIR)/grype"; \
		if [ ! -x "$$grype" ]; then \
			command -v go >/dev/null || { echo 'Install Go to bootstrap Grype for make scan.' >&2; exit 1; }; \
			GOBIN="$(GRYPE_BIN_DIR)" go install github.com/anchore/grype/cmd/grype@$(GRYPE_VERSION); \
		fi; \
	fi; \
	"$$grype" dir:. --exclude './target/**' --exclude './.git/**'

check-figures: figures
	git diff --exit-code docs/images

# The interactive tour.
showcase:
	cargo run -q --example showcase

# Every widget, in this terminal's colors.
gallery:
	cargo run -q --example gallery --features samples

# Redraw the pictures in docs/ from the widgets and the showcase.
figures:
	cargo run -q --locked --example gallery --all-features -- --figures docs/images
	cargo run -q --locked --example showcase --all-features -- --figures docs/images
