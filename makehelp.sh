#!/usr/bin/env bash
set -euo pipefail

# ============================================================================
# makehelp.sh — Complex logic extracted from Makefile
# ============================================================================
# The Makefile defines WHAT; this script implements HOW for anything too
# complex for inline make recipes (>10 lines, OS branching, multi-step ops).
# ============================================================================

BINARY_DIR="./target"
INSTALL_DIR="${HOME:?}/.local/bin"
BINARY_NAME="rustorm"
BINARIES=(rustorm rustorm-tui rustorm-gui rustorm-gpui)
GO_LICENSES_VERSION="v2.0.1"
DOCS_DIR="./docs"
DOCS_OUT="./build/docs"
DOCS_PORT="${DOCS_PORT:-8000}"
HISTORY_PHRASES='recently|previously|as of|we now|has been changed'

# ---------------------------------------------------------------------------
# Helper functions
# ---------------------------------------------------------------------------

check_command() {
    if ! command -v "$1" &>/dev/null; then
        echo "Error: $1 is required but not installed" >&2
        return 1
    fi
}

have_cargo_project() {
    [[ -f Cargo.toml ]]
}

no_cargo_yet() {
    echo "no Cargo project yet ($1 skipped); the project is in its definition stage — see docs/cli.md"
}

# ---------------------------------------------------------------------------
# Command functions
# ---------------------------------------------------------------------------

cmd_prereqs() {
    echo "Checking prerequisites..."
    case "$(uname -s)" in
        Darwin)
            echo "macOS detected"
            check_command brew || { echo "Install Homebrew first: https://brew.sh" >&2; exit 1; }
            command -v cargo &>/dev/null || brew install rustup-init
            command -v go &>/dev/null || brew install go
            ;;
        Linux)
            echo "Linux detected"
            command -v cargo &>/dev/null || echo "Install Rust with: curl https://sh.rustup.rs -sSf | sh"
            command -v go &>/dev/null || echo "Install Go from https://go.dev/dl/"
            ;;
        *)
            echo "Unsupported OS: $(uname -s)" >&2
            exit 1
            ;;
    esac
    command -v cargo-deny &>/dev/null || echo "Install cargo-deny for 'make licenses': cargo install cargo-deny"
    echo "Prerequisite check complete"
}

cmd_build() {
    have_cargo_project || { no_cargo_yet build; return 0; }
    build_everything debug
}

cmd_build_production() {
    have_cargo_project || { no_cargo_yet build-production; return 0; }
    build_everything release
}

build_everything() {
    # Every Rust crate and target, the Go rustorm-tui and its tests, in
    # profile $1. Both toolchains are checked before anything compiles.
    require_cargo
    require_go
    local flags=()
    [[ "$1" != release ]] || flags+=(--release)
    cargo build --workspace --all-targets ${flags[@]+"${flags[@]}"}
    cmd_build_tui "$1"
    (cd tui && go test -run '^$' ./... >/dev/null)
}

target_dir() {
    local path="${CARGO_TARGET_DIR:-$BINARY_DIR}"
    case "$path" in
        /*) printf '%s\n' "$path" ;;
        *)  printf '%s/%s\n' "$PWD" "${path#./}" ;;
    esac
}

require_cargo() {
    command -v cargo >/dev/null || {
        echo "Error: install Rust from https://rustup.rs and add cargo to PATH." >&2
        return 1
    }
}

require_go() {
    command -v go >/dev/null || {
        echo "Error: install Go from https://go.dev/dl/ and add go to PATH." >&2
        return 1
    }
}

cmd_build_tui() {
    # rustorm-tui goes beside the rustorm binary of profile $1 (debug or
    # release): each finds the other in its own directory.
    require_go
    local output
    output="$(target_dir)/$1/rustorm-tui"
    [[ "$(go env GOOS)" != windows ]] || output+=.exe
    (cd tui && go build -o "$output" .)
}

cmd_test_tui() {
    require_go
    local backend
    backend="$(target_dir)/debug/rustorm"
    [[ "$(go env GOOS)" != windows ]] || backend+=.exe
    (cd tui && RUSTORM_BIN="${RUSTORM_BIN:-$backend}" go test ./... "$@")
}

with_built_binaries() {
    # Runs a command with the debug rustorm and rustorm-tui named for tests.
    require_go
    local target suffix=
    target="$(target_dir)"
    [[ "$(go env GOOS)" != windows ]] || suffix=.exe
    RUSTORM_BIN="$target/debug/rustorm$suffix" \
        RUSTORM_GO_TUI_BIN="$target/debug/rustorm-tui$suffix" \
        "$@"
}

cmd_test_parity() {
    with_built_binaries cargo test -p rustorm-parity "$@"
}

cmd_test() {
    # No argument: every Rust and Go test. With arguments: cargo test with them.
    have_cargo_project || { no_cargo_yet test; return 0; }
    if [[ $# -gt 0 ]]; then
        cargo test "$@"
    else
        with_built_binaries cargo test --workspace
        cmd_test_tui
    fi
}

cmd_lint() {
    # No argument: whole workspace. With a crate name: that crate only (fast).
    have_cargo_project || { no_cargo_yet lint; return 0; }
    if [[ $# -gt 0 ]]; then
        cargo clippy -p "$1" --all-targets -- -D warnings
    else
        cargo clippy --workspace --all-targets -- -D warnings
        (cd tui && go vet ./...)
    fi
}

cmd_fmt() {
    have_cargo_project || { no_cargo_yet fmt; return 0; }
    cargo fmt
}

cmd_docs_check() {
    # Every doc must exist and describe the system as it is: no change history.
    local failed=0 doc
    for doc in "$@"; do
        if [[ ! -f "$doc" ]]; then
            echo "MISSING  $doc"
            failed=1
            continue
        fi
        if grep -niE "$HISTORY_PHRASES" "$doc" >/dev/null; then
            echo "HISTORY  $doc"
            grep -niE "$HISTORY_PHRASES" "$doc" | sed 's/^/           /'
            failed=1
            continue
        fi
        echo "ok       $doc"
    done
    check_doc_links "$@" README.md || failed=1
    if [[ $failed -ne 0 ]]; then
        echo "docs-check failed" >&2
        exit 1
    fi
    echo "docs-check passed ($# docs)"
}

check_doc_links() {
    # Every relative Markdown link outside fenced code resolves to a file.
    local file link target broken=0
    for file in "$@"; do
        [[ -f "$file" ]] || continue
        while IFS= read -r link; do
            target="${link%%#*}"
            [[ -n "$target" && "$target" != /* && ! "$target" =~ ^[a-zA-Z][a-zA-Z0-9+.-]*: ]] || continue
            [[ -e "$(dirname "$file")/$target" ]] || {
                echo "LINK     $file: $link"
                broken=1
            }
        done < <(awk '/^[[:space:]]*```/ {code = !code; next} !code' "$file" \
            | grep -oE '\]\([^) ]+\)' | sed -E 's/^\]\((.*)\)$/\1/' || true)
    done
    return "$broken"
}

cmd_docs_api() {
    require_cargo
    cargo doc --quiet --workspace --no-deps
    mkdir -p "$DOCS_OUT"
    rm -rf "${DOCS_OUT:?}/api"
    cp -R "$(target_dir)/doc" "$DOCS_OUT/api"
    echo "API reference: $DOCS_OUT/api/rustorm_core/index.html"
}

cmd_docs() {
    mkdir -p "$DOCS_OUT"
    cp -R "$DOCS_DIR/." "$DOCS_OUT/"
    echo "Docs built: $DOCS_OUT"
}

cmd_docs_serve() {
    check_command python3
    echo "Serving $DOCS_OUT at http://localhost:$DOCS_PORT (Ctrl-C to stop)"
    exec python3 -m http.server "$DOCS_PORT" --bind 127.0.0.1 --directory "$DOCS_OUT"
}

cmd_docs_tutorial() {
    local runner="$DOCS_DIR/tutorials/run.sh"
    [[ -x "$runner" ]] || {
        echo "Error: no tutorials at $runner; build them with the /tutorial skill." >&2
        exit 1
    }
    exec "$runner" "$@"
}

cmd_licenses() {
    # D20: no copyleft anywhere in the dependency tree, direct or transitive.
    have_cargo_project || { no_cargo_yet licenses; return 0; }
    check_command cargo-deny || { echo "Install it with: cargo install cargo-deny" >&2; exit 1; }
    [[ -f deny.toml ]] || { echo "Error: deny.toml missing — add one with a copyleft deny list (GPL, LGPL, AGPL, SSPL, EUPL, CC-BY-SA)" >&2; exit 1; }
    cargo deny check licenses
    cmd_licenses_go
}

cmd_licenses_go() {
    require_go
    cd tui
    go run "github.com/google/go-licenses/v2@$GO_LICENSES_VERSION" check \
        --ignore github.com/tmctec/rustorm/tui \
        --include_tests --allowed_licenses=Apache-2.0,BSD-2-Clause,BSD-3-Clause,ISC,MIT ./...
}

cmd_run() {
    # run = the most common thing rustorm does: list the hosts in ~/.ssh/config.
    if [[ $# -gt 0 ]]; then
        exec cargo run --quiet -p "$BINARY_NAME" -- "$@"
    fi
    exec cargo run --quiet -p "$BINARY_NAME" -- list
}

cmd_run_tui() {
    # The terminal UI needs a real tty; say so instead of dumping a backtrace.
    if [[ ! -t 0 || ! -t 1 ]]; then
        echo "Error: rustorm-tui needs an interactive terminal (stdin and stdout must be a tty)" >&2
        exit 1
    fi
    exec "$(target_dir)/debug/rustorm-tui" "$@"
}

cmd_run_gui() {
    exec cargo run --quiet -p rustorm-gui -- "$@"
}

cmd_bench() {
    # $1 is the results file; the rest goes to the runner.
    local out="$1" bin
    shift
    bin="$(target_dir)/release"
    "$bin/rustorm-bench" run --egui "$bin/rustorm-gui" --gpui "$bin/rustorm-gpui" \
        --fixtures "$(target_dir)/bench-fixtures" --out "$out" "$@"
}

must_be_invalid() {
    # Every entry of results file $1 is invalid, names reason $2 and has no figure.
    jq -e --arg why "$2" '(.entries | length > 0) and all(.entries[];
        .status == "invalid" and (has("metrics") | not) and any(.reasons[]; contains($why)))
        and all(.pairs[]; has("runs") | not)' "$1" >/dev/null || {
        echo "Error: $1 is not invalid for: $2" >&2
        return 1
    }
    echo "invalid as it must be: $2"
}

cmd_bench_smoke() {
    check_command jq
    local dir
    dir="$(target_dir)/bench-smoke"
    mkdir -p "$dir"
    cmd_bench "$dir/smoke.json" --smoke --hosts 100 --runs 2 --cold-runs 2
    jq -e '(.entries | length == 4) and all(.entries[]; .status == "valid" and .hosts_loaded == 100)' \
        "$dir/smoke.json" >/dev/null
    if cmd_bench "$dir/mismatch.json" --smoke --hosts 100 --gpui-hosts 120 --runs 1 --cold-runs 1 --scenarios cold-start; then
        echo "Error: a host count mismatch passed" >&2
        return 1
    fi
    must_be_invalid "$dir/mismatch.json" "host counts differ"
    if cmd_bench "$dir/timeout.json" --smoke --hosts 100 --runs 1 --timeout 2 --scenarios idle; then
        echo "Error: a timeout passed" >&2
        return 1
    fi
    must_be_invalid "$dir/timeout.json" "timed out"
}

cmd_install_dev() {
    # install-dev creates SYMLINKS so rebuilds work without reinstalling
    have_cargo_project || { no_cargo_yet install-dev; return 0; }
    mkdir -p "$INSTALL_DIR"
    local b binary dir
    dir="$(target_dir)/debug"
    for b in "${BINARIES[@]}"; do
        binary="${dir}/${b}"
        [[ -x "$binary" ]] || { echo "Error: $binary not found (run 'make build' first)" >&2; exit 1; }
        ln -sf "$binary" "${INSTALL_DIR}/${b}"
        echo "Installed: ${INSTALL_DIR}/${b} -> ${binary} (symlink)"
    done
}

cmd_install_production() {
    # install-production COPIES binaries (self-contained, works after source removal)
    have_cargo_project || { no_cargo_yet install-production; return 0; }
    mkdir -p "$INSTALL_DIR"
    local b binary dir
    dir="$(target_dir)/release"
    for b in "${BINARIES[@]}"; do
        binary="${dir}/${b}"
        [[ -x "$binary" ]] || { echo "Error: $binary not found (run 'make build-production' first)" >&2; exit 1; }
        cp -f "$binary" "${INSTALL_DIR}/${b}"
        chmod +x "${INSTALL_DIR}/${b}"
        echo "Installed: ${INSTALL_DIR}/${b} (copy)"
    done
}

cmd_uninstall() {
    local b
    for b in "${BINARIES[@]}"; do
        rm -f "${INSTALL_DIR:?}/${b:?}"
        echo "Uninstalled: ${INSTALL_DIR}/${b}"
    done
}

# ---------------------------------------------------------------------------
# Dispatcher — one entry per makehelp.sh-delegated target
# ---------------------------------------------------------------------------

case "${1:-}" in
    prereqs)            cmd_prereqs ;;
    build)              cmd_build ;;
    build-production)   cmd_build_production "${2:-}" ;;
    build-tui)          cmd_build_tui "$2" ;;
    test)               shift; cmd_test "$@" ;;
    test-tui)           shift; cmd_test_tui "$@" ;;
    test-parity)        shift; cmd_test_parity "$@" ;;
    lint)               shift; cmd_lint "$@" ;;
    fmt)                cmd_fmt ;;
    docs)               cmd_docs ;;
    docs-api)           cmd_docs_api ;;
    docs-check)         shift; cmd_docs_check "$@" ;;
    docs-serve)         cmd_docs_serve ;;
    docs-tutorial)      shift; cmd_docs_tutorial "$@" ;;
    licenses)           cmd_licenses ;;
    licenses-go)        cmd_licenses_go ;;
    run)                shift; cmd_run "$@" ;;
    run-tui)            shift; cmd_run_tui "$@" ;;
    run-gui)            shift; cmd_run_gui "$@" ;;
    bench)              shift; cmd_bench "$@" ;;
    bench-smoke)        cmd_bench_smoke ;;
    install-dev)        cmd_install_dev ;;
    install-production) cmd_install_production ;;
    uninstall)          cmd_uninstall ;;
    *)
        echo "Usage: $0 {prereqs|build|build-production|build-tui|test|test-tui|test-parity|lint|fmt|docs|docs-api|docs-check|docs-serve|docs-tutorial|licenses|licenses-go|run|run-tui|run-gui|bench|bench-smoke|install-dev|install-production|uninstall}" >&2
        exit 1
        ;;
esac
