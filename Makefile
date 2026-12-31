# Local runs prefix cargo with cargo-gc, which removes stale build artifacts.
# CI runs set CARGO=cargo, because each CI run starts with an empty target directory.
CARGO ?= cargo gc
MUSL_TARGETS := x86_64-unknown-linux-musl aarch64-unknown-linux-musl
# Lazy, so only the icu recipe runs rustc.
HOST_TARGET = $(shell rustc -vV | sed -n 's/^host: //p')
LIZARD_EXCLUDE := --exclude 'tools/capture/.venv/*'
# The python of the ziglang package with the zig that tools/icu/build.sh pins
# (zig_pin), installed with `uv tool install ziglang==<zig_pin>`. Both the ICU
# build and cargo-zigbuild, which tries `python -m ziglang` before `zig`, use it.
ZIG_PYTHON ?= $(shell uv tool dir)/ziglang/bin/python

IMAGES ?= go rust node python php java dotnet swift full
# A published package that the job images take their unchanged layers from.
IMAGE_PACKAGE ?=
LICENSES ?= target/THIRD_PARTY_LICENSES.txt

.PHONY: icu build test web-test fmt-check clippy lint complexity gitea-test capture-check musl images licenses packages check

# openrunner-icu links static ICU archives; the script skips a current build.
icu:
	tools/icu/build.sh $(HOST_TARGET)

build: icu
	$(CARGO) build --workspace --all-targets

test: icu
	$(CARGO) test --workspace --all-targets

# The scripts of the web interface and of the agent plugin; needs Node.js 22.7 or
# later and no package.
web-test:
	node --test crates/openrunner/web/tests/page.test.js tools/plugin/opencode.test.js

fmt-check:
	cargo fmt --all --check

clippy: icu
	$(CARGO) clippy --workspace --all-targets -- -D warnings

lint: fmt-check clippy

complexity:
	lizard -C 10 -w -l rust -l python -l javascript $(LIZARD_EXCLUDE) crates plugins tools/capture tools/gitea tools/licenses tools/plugin

# Runs jobs of the Gitea and Forgejo versions in tools/gitea/SHA256SUMS; needs Linux with
# Docker.
gitea-test: icu
	$(CARGO) build -p openrunner
	python3 tools/gitea/live_test.py target/debug/openrunner

capture-check:
	cd tools/capture && uv run ruff format --check . ../gitea ../licenses && uv run ruff check . ../gitea ../licenses && uv run python -m unittest discover -s tests -t . && uv run python -m unittest discover -s ../licenses
	pyright

musl:
	for target in $(MUSL_TARGETS); do ZIG="$(ZIG_PYTHON) -m ziglang" tools/icu/build.sh $$target && CARGO_ZIGBUILD_PYTHON_PATH="$(ZIG_PYTHON)" $(CARGO) zigbuild --release --target $$target || exit 1; done

# Builds and checks the job images for the architecture of this machine.
images:
	for name in $(IMAGES); do images/build.sh $$name $(IMAGE_PACKAGE) && images/test.sh $$name openrunner-job:$$name || exit 1; done

# Writes the license texts of the third-party code in the released binaries, and
# stops when a component has none.
licenses:
	python3 tools/licenses/generate.py --zig "$$("$(ZIG_PYTHON)" -c 'import os, ziglang; print(os.path.dirname(ziglang.__file__))')" $(LICENSES)

# Builds the .deb and .rpm packages from the binaries of `make musl` into
# target/packages and installs those of this machine in containers.
packages: VERSION = $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
packages: licenses
	deploy/package/build.sh $(VERSION) x64 target/x86_64-unknown-linux-musl/release/openrunner $(LICENSES) target/packages
	deploy/package/build.sh $(VERSION) arm64 target/aarch64-unknown-linux-musl/release/openrunner $(LICENSES) target/packages
	deploy/package/test.sh $(VERSION) target/packages

check: lint test web-test complexity capture-check
