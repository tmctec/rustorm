# ============================================================================
# rustorm Makefile
# ============================================================================
# 2-Layer System: This Makefile defines WHAT to do.
# Complex logic (>10 lines, OS branching) goes in makehelp.sh (HOW to do it).
# The Cargo workspace lives under crates/: rustorm (CLI), rustorm-core (library),
# rustorm-gui and rustorm-gpui. The terminal UI, rustorm-tui, is the Go module
# in tui/.
# ============================================================================

.DEFAULT_GOAL := help

# ---------------------------------------------------------------------------
# Variables (Rust toolchain)
# ---------------------------------------------------------------------------

BUILD_CMD := cargo build
TEST_CMD := cargo test
LINT_CMD := cargo clippy
FMT_CMD := cargo fmt

BINARY_DIR := ./target
COVERAGE_FILE := tarpaulin-report.html
DOCS := docs/about.md docs/features.md docs/cli.md docs/functionality.md docs/prd.md docs/USERGUIDE.md docs/tui.md docs/gui.md

VERSION := $(shell git describe --tags 2>/dev/null || echo "0.0.0-dev")

# ---------------------------------------------------------------------------
# Targets
# ---------------------------------------------------------------------------

##@ General

.PHONY: help
help:  ## Display this help message
	@awk 'BEGIN {FS = ":.*##"; printf "\nUsage:\n  make \033[36m<target>\033[0m\n"} \
		/^[a-zA-Z_-]+:.*?##/ { printf "  \033[36m%-20s\033[0m %s\n", $$1, $$2 } \
		/^##@/ { printf "\n\033[1m%s\033[0m\n", substr($$0, 5) }' $(MAKEFILE_LIST)

.PHONY: prereqs
prereqs:  ## Check and install prerequisites (rustup and Go toolchains)
	@./makehelp.sh prereqs

##@ Build

.PHONY: all
all: build  ## Alias for build — builds everything

.PHONY: build
build:  ## Build every Rust crate, test and example, and the Go rustorm-tui with its tests (debug)
	@./makehelp.sh build

.PHONY: build-production
build-production:  ## Build everything that build does, optimized, into target/release
	@./makehelp.sh build-production $(VERSION)

.PHONY: build-cli
build-cli:  ## Build the Rustorm CLI
	@$(BUILD_CMD) -p rustorm

.PHONY: build-gui
build-gui:  ## Build the egui desktop app
	@$(BUILD_CMD) -p rustorm-gui

.PHONY: build-gpui
build-gpui:  ## Build the GPUI desktop app
	@$(BUILD_CMD) -p rustorm-gpui

.PHONY: build-tui
build-tui: build-cli  ## Build the Go terminal UI, rustorm-tui, and its rustorm CLI backend
	@./makehelp.sh build-tui debug

.PHONY: build-bench
build-bench:  ## Build the release GUIs and the benchmark runner
	@$(BUILD_CMD) --release -p rustorm-gui -p rustorm-gpui -p rustorm-bench

##@ Test

.PHONY: test
test: build-tui  ## Run every Rust and Go test (core, cli examples, gui, gpui, parity, terminal UI)
	@./makehelp.sh test

.PHONY: test-unit
test-unit:  ## Run rustorm-core's library tests only (fast)
	@./makehelp.sh test -p rustorm-core --lib

.PHONY: test-core
test-core:  ## Run every rustorm-core test (model, ops, keyspec, meta, projection, combine, include, workspace, io, lexer)
	@./makehelp.sh test -p rustorm-core

.PHONY: test-meta
test-meta: build-cli  ## Run the host-metadata and reading-output suites across core, TUI and GUI (meta-*, read-*, mt-*, mg-*)
	@./makehelp.sh test -p rustorm-core --test meta --test projection
	@./makehelp.sh test-tui -run '^Test_mt_'
	@./makehelp.sh test -p rustorm-gui --test meta

.PHONY: test-reconcile
test-reconcile: build-tui  ## Run the reconcile suites across core, CLI, TUI, GUI and parity (rec-*, rcl-*, rct-*, rcg-*, par-16..18)
	@./makehelp.sh test -p rustorm-core --test reconcile
	@./makehelp.sh test -p rustorm --test cli_cases rcl_
	@./makehelp.sh test-tui -run '^Test_rct_'
	@./makehelp.sh test -p rustorm-gui --test reconcile
	@./makehelp.sh test-parity --test parity -- par_16 par_17 par_18

.PHONY: test-combine
test-combine: build-cli  ## Run the combine suites across core, CLI, TUI and GUI (combine-*, cmb-*, uicmb-*)
	@./makehelp.sh test -p rustorm-core --test combine
	@./makehelp.sh test -p rustorm --test cli_cases -- combine cmb_
	@./makehelp.sh test-tui -run '^Test_(uicmb|combine|rpc_combine)_'
	@./makehelp.sh test -p rustorm-gui --test combine

.PHONY: test-cleanup
test-cleanup: build-cli  ## Run the cleanup suites across core, CLI, TUI and GUI (cln-*, uicln-*)
	@./makehelp.sh test -p rustorm-core --test cleanup
	@./makehelp.sh test -p rustorm --test cli_cases -- cleanup cln_
	@./makehelp.sh test-tui -run '^Test_(uicln|cleanup)_'
	@./makehelp.sh test -p rustorm-gui --test cleanup

.PHONY: test-sshd-proof
test-sshd-proof: build  ## Prove `rustorm cleanup --auth` against a real sshd in the .iz sshd-proof container (needs izmachine + docker)
	@./scripts/sshd-proof.sh

.PHONY: test-cli
test-cli:  ## Run the rustorm CLI tests, including every docs/cli.md example
	@./makehelp.sh test -p rustorm

.PHONY: test-tui
test-tui: build-cli  ## Run the Go terminal UI's frame, rpc and pty tests against the rustorm CLI
	@./makehelp.sh test-tui

.PHONY: test-gui
test-gui:  ## Run the rustorm-gui kittest suite
	@./makehelp.sh test -p rustorm-gui

.PHONY: test-gpui
test-gpui:  ## Run the headless GPUI test suite
	@./makehelp.sh test -p rustorm-gpui

.PHONY: test-bench
test-bench:  ## Run the benchmark's fixture and validity tests (perf-1, perf-7)
	@./makehelp.sh test -p rustorm-bench

GUI_WALKTHROUGH ?= target/gui-walkthrough.txt

.PHONY: test-parity
test-parity: build-tui  ## Compare the files, backups and messages of the CLI, the Go TUI, rustorm-gui and rustorm-gpui (par-1..26)
	@./makehelp.sh test-parity

.PHONY: fixtures-read
fixtures-read: build  ## Regenerate the docs/cli.md Reading output fixtures with the built rustorm binary
	@./scripts/make-read-fixtures.sh

.PHONY: test-gui-walkthrough
test-gui-walkthrough:  ## Drive the GUI follow, settings (filled/all, Add setting, Notes & location), Conflicts, Combine, Cleanup and editor completion flows; write what they show to GUI_WALKTHROUGH
	@RUSTORM_GUI_EVIDENCE=$(abspath $(GUI_WALKTHROUGH)) ./makehelp.sh test -p rustorm-gui --test settings gui_walkthrough -- --ignored
	@echo "walkthrough written to $(GUI_WALKTHROUGH)"

##@ Quality

.PHONY: lint
lint:  ## Run clippy on the whole workspace, warnings as errors (slow cold: egui tree, ~10 min)
	@./makehelp.sh lint

.PHONY: lint-core
lint-core:  ## Run clippy on rustorm-core only
	@./makehelp.sh lint rustorm-core

.PHONY: lint-cli
lint-cli:  ## Run clippy on the rustorm CLI crate only
	@./makehelp.sh lint rustorm

.PHONY: lint-tui
lint-tui:  ## Run go vet on the Go terminal UI
	@cd tui && go vet ./...

.PHONY: lint-gui
lint-gui:  ## Run clippy on rustorm-gui only
	@./makehelp.sh lint rustorm-gui

.PHONY: lint-ui
lint-ui:  ## Run clippy on shared desktop app logic
	@./makehelp.sh lint rustorm-ui

.PHONY: lint-gpui
lint-gpui:  ## Run clippy on rustorm-gpui only
	@./makehelp.sh lint rustorm-gpui

.PHONY: lint-parity
lint-parity:  ## Run clippy on the rustorm-parity test crate only
	@./makehelp.sh lint rustorm-parity

.PHONY: lint-bench
lint-bench:  ## Run clippy on the benchmark crate only
	@./makehelp.sh lint rustorm-bench

.PHONY: fmt
fmt:  ## Format code with cargo fmt
	@./makehelp.sh fmt

.PHONY: licenses
licenses:  ## Check Rust and Go dependency licenses against the allowed licenses
	@./makehelp.sh licenses

.PHONY: licenses-go
licenses-go:  ## Check Go dependency licenses, including test dependencies
	@./makehelp.sh licenses-go

.PHONY: check
check: lint test docs-check licenses  ## Run lint + test + docs-check + licenses together

##@ Docs

.PHONY: docs
docs: docs-api  ## Build the product docs and the Rust API reference into ./build/docs
	@./makehelp.sh docs

.PHONY: docs-api
docs-api:  ## Generate the Rust API reference with cargo doc
	@./makehelp.sh docs-api

.PHONY: docs-check
docs-check:  ## Verify every product doc exists and has no change-history phrasing or broken link
	@./makehelp.sh docs-check $(DOCS)

.PHONY: docs-serve
docs-serve: docs  ## Preview the docs at http://localhost:8000 (DOCS_PORT=N for another port)
	@./makehelp.sh docs-serve

.PHONY: docs-run
docs-run: docs-serve  ## Alias for docs-serve

.PHONY: docs-tutorial
docs-tutorial:  ## Launch the tutorial menu in docs/tutorials/
	@./makehelp.sh docs-tutorial $(ARGS)

##@ Install

.PHONY: install
install: install-dev  ## Alias for install-dev

.PHONY: install-dev
install-dev: build  ## Symlink the four debug binaries into ~/.local/bin
	@./makehelp.sh install-dev

.PHONY: install-production
install-production: build-production  ## Copy the four release binaries into ~/.local/bin
	@./makehelp.sh install-production

.PHONY: uninstall
uninstall:  ## Remove the installed rustorm, rustorm-tui, rustorm-gui and rustorm-gpui binaries
	@./makehelp.sh uninstall

##@ Development

.PHONY: dev
dev: fmt test build  ## Format, test, and build

.PHONY: cycle
cycle: uninstall clean build install  ## Full clean rebuild and install

.PHONY: run
run: build  ## Run `rustorm list` on ~/.ssh/config (ARGS="..." runs any other rustorm command)
	@./makehelp.sh run $(ARGS)

.PHONY: run-tui
run-tui: build-tui  ## Launch the rustorm-tui terminal UI on ~/.ssh/config (ARGS="--config FILE" for another file)
	@./makehelp.sh run-tui $(ARGS)

.PHONY: run-gui
run-gui: build-gui  ## Launch the rustorm-gui egui window on ~/.ssh/config (ARGS="--config FILE" for another file)
	@./makehelp.sh run-gui $(ARGS)

.PHONY: run-gpui
run-gpui: build-gpui  ## Launch the GPUI desktop app (ARGS="--config FILE" for another file)
	@cargo run --quiet -p rustorm-gpui -- $(ARGS)

BENCH_RESULTS ?= crates/rustorm-bench/results/results.json

.PHONY: bench
bench: build-bench  ## Benchmark rustorm-gui against rustorm-gpui into BENCH_RESULTS (macOS, ~45 min, opens windows)
	@./makehelp.sh bench $(BENCH_RESULTS) $(ARGS)

.PHONY: bench-report
bench-report:  ## Write REPORT.md and its charts beside BENCH_RESULTS
	@python3 -B crates/rustorm-bench/scripts/report.py $(BENCH_RESULTS) $(dir $(BENCH_RESULTS))

.PHONY: bench-check
bench-check:  ## Recompute every number in REPORT.md and its charts from BENCH_RESULTS
	@python3 -B crates/rustorm-bench/scripts/check_report.py $(BENCH_RESULTS) $(dir $(BENCH_RESULTS))

.PHONY: bench-smoke
bench-smoke: build-bench  ## Prove the benchmark runs: 2 pairs per scenario on 100 hosts, then a forced mismatch and a forced timeout
	@./makehelp.sh bench-smoke

##@ Cleanup

.PHONY: clean
clean:  ## Remove build artifacts
	@rm -rf ./target ./build/docs ./tarpaulin-report.html

.PHONY: clean-all
clean-all: clean  ## Deep clean including the reference clones under .claude/iterate/research
	@rm -rf ./.claude/iterate/research/storm ./.claude/iterate/research/ssh-config
