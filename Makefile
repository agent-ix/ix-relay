# =============================================================================
# ix-relay Makefile
# =============================================================================

CARGO ?= cargo

.PHONY: help
help:
	@echo "Available targets:"
	@echo "  make figures          - Regenerate docs/images from docs/images/figures.json (ixd build)"
	@echo "  make figures-check    - Fail when docs/images are stale; writes nothing"
	@echo "  make fmt              - Format with rustfmt"
	@echo "  make fmt-check        - Verify formatting (CI gate)"
	@echo "  make lint             - Clippy with -D warnings"
	@echo "  make test             - cargo test"
	@echo "  make build            - Release build"
	@echo "  make clean            - cargo clean"
	@echo "  make deny             - cargo deny check licenses"
	@echo "  make audit-unsafe     - Enforce // SAFETY: comments on unsafe blocks"
	@echo "  make docs             - cargo doc, denying missing/broken doc links"
	@echo "  make fuzz             - Property-based fuzz lanes at a raised case count (see fuzz/README.md)"
	@echo "  make check-matrix     - Recount spec/tests.md against its summary tables"
	@echo "  make ci               - All CI gates locally (fmt-check + lint + test-redis + deny + audit-unsafe + docs + check-matrix)"
	@echo "  make module-package   - Package the ix relay module (VERSION=X.Y.Z)"

# =============================================================================
# Format / Lint / Test
# =============================================================================

.PHONY: fmt
fmt:
	$(CARGO) fmt --all

.PHONY: fmt-check
fmt-check:
	$(CARGO) fmt --all -- --check

.PHONY: lint
lint:
	$(CARGO) clippy --workspace --all-targets -- -D warnings

.PHONY: test
test:
	$(CARGO) test --workspace

# Same tests, plus the Redis integration tests, against a throwaway redis:7 container.
.PHONY: test-redis
test-redis:
	bash scripts/test-with-redis.sh

# The `fuzz_*` tests are proptest-driven fuzz lanes (arbitrary bytes and
# adversarial strings, raised case counts). They are `#[ignore]`d in a plain
# `make test`; this runs only them, against a throwaway redis:7 so the
# Redis-backed ones run too. FUZZ_CASES sets proptest's case count per test.
# See fuzz/README.md for what this is and what coverage-guided fuzzing adds.
FUZZ_CASES ?= 5000

.PHONY: fuzz
fuzz:
	PROPTEST_CASES=$(FUZZ_CASES) bash scripts/test-with-redis.sh -- --ignored fuzz_

.PHONY: build
build:
	$(CARGO) build --release

.PHONY: build-agent-msg
build-agent-msg:
	$(CARGO) build --release -p agent-msg

.PHONY: clean
clean:
	$(CARGO) clean

# =============================================================================
# Supply chain & safety
# =============================================================================

.PHONY: deny
deny:
	$(CARGO) deny check licenses

.PHONY: cargo-audit
cargo-audit:
	$(CARGO) audit

.PHONY: audit-unsafe
audit-unsafe:
	bash scripts/check_unsafe_comments.sh

# =============================================================================
# Documentation
# =============================================================================

# cargo doc is a separate lint pass from clippy: rustdoc-only lints such as
# rustdoc::broken_intra_doc_links only fire here, never under `make lint`.
.PHONY: docs
docs:
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc --workspace --no-deps --all-features

# The test matrix's summary tables must reconcile with its rows.
.PHONY: check-matrix
check-matrix:
	$(CARGO) run --quiet -p relay-tools --bin check-test-matrix

# =============================================================================
# Composite
# =============================================================================

.PHONY: ci
ci: fmt-check lint test-redis deny audit-unsafe docs check-matrix

# Native deployment smoke check with the installed Redis; isolated Unix socket only.
.PHONY: test-native-redis
test-native-redis:
	bash scripts/test-native-redis.sh

.PHONY: test-native-readiness
test-native-readiness:
	bash scripts/test-native-readiness.sh

# =============================================================================
# Documentation figures
# =============================================================================
# docs/images/figures.json defines the figures; `ixd build` (agent-ix/ix-diagrams) renders them.
# Install it with: cargo install --git https://github.com/agent-ix/ix-diagrams ix-diagrams

IXD ?= ixd

.PHONY: figures
figures:
	$(IXD) build docs/images/figures.json --out docs/images

.PHONY: figures-check
figures-check:
	$(IXD) build docs/images/figures.json --out docs/images --check

# =============================================================================
# ix module
# =============================================================================
# `ix relay` runs the released agent-msg. The package format, digest and index come
# from ix-module-release of quire-cli. Build one binary for each platform first.

IX_MODULE_RELEASE_REV ?= 43875f49eb78bfbe218fc6be475a1fdb9847a0f2
MODULE_BINARIES ?= dist/bin
MODULE_OUT ?= dist/ix-module
MODULE_TOOLS ?= $(CURDIR)/target/module-tools

# make module-package VERSION=X.Y.Z
.PHONY: module-package
module-package:
	@test -n "$(VERSION)" || { echo "name the version: make module-package VERSION=<X.Y.Z>"; exit 2; }
	$(CARGO) install --locked --git https://github.com/agent-ix/quire-cli --rev $(IX_MODULE_RELEASE_REV) --root $(MODULE_TOOLS) ix-module-release
	$(MODULE_TOOLS)/bin/ix-module-release package --version "$(VERSION)" --module module --out $(MODULE_OUT) \
		linux/x86_64=$(MODULE_BINARIES)/x86_64-unknown-linux-gnu/agent-msg \
		linux/aarch64=$(MODULE_BINARIES)/aarch64-unknown-linux-gnu/agent-msg \
		macos/aarch64=$(MODULE_BINARIES)/aarch64-apple-darwin/agent-msg
