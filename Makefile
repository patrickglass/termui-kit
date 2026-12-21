.PHONY: ci test showcase gallery figures

# Everything CI checks.
ci:
	cargo fmt --check
	cargo clippy --locked --all-targets --all-features -- -D warnings
	cargo clippy --locked --lib --no-default-features -- -D warnings
	cargo test --locked --all-features --lib --tests --examples
	cargo test --locked --all-features --doc
	RUSTDOCFLAGS="-D warnings" cargo doc --locked --all-features --no-deps
	$(MAKE) figures
	git diff --exit-code docs/images

test:
	cargo test --all-features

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
