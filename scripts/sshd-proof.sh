#!/usr/bin/env bash
set -euo pipefail

# ============================================================================
# sshd-proof.sh — prove `rustorm cleanup --auth` against a real OpenSSH server
# ============================================================================
# Brings up the throwaway container `.iz` defines as [machine.sshd-proof],
# starts sshd in it, then runs rustorm against a fixture HOME (never ~/.ssh):
# a host defined twice, the live block with a wrong user and the copy with the
# right one, plus a second name for the same target. The proof passes when
# cleanup reports live `auth failure` and copy `works`, `--apply` takes the
# copy, a real `ssh` login through the result succeeds, and `--fold` leaves no
# duplicates. A second fixture HOME proves automatic resolution: a host where
# only one side logs in (auto-5), and one where only a merged candidate does
# (auto-6), each resolved by `reconcile`, written by `--apply` and logged in
# to through the result.
#
# SSHD_PROOF_HOST and SSHD_PROOF_PORT name where the container's sshd answers
# from this machine (default 127.0.0.1:22022, the port `.iz` publishes). When
# the docker daemon runs on another host, forward that port here first, for
# example: ssh -N -L 127.0.0.1:22022:127.0.0.1:22022 <docker-host>
# SSHD_PROOF_IZFILE names another .iz file to bring the container up from,
# for a docker host where port 22022 is taken (set SSHD_PROOF_PORT to match).
# KEEP_HOME=1 keeps the fixture HOME for inspection.
# ============================================================================

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
KEY_DIR="$ROOT/target/sshd-proof"
KEY="$KEY_DIR/id_ed25519"
HOST="${SSHD_PROOF_HOST:-127.0.0.1}"
PORT="${SSHD_PROOF_PORT:-22022}"
RUSTORM="$ROOT/target/debug/rustorm"

fail() { echo "sshd-proof: $*" >&2; exit 1; }
step() { echo "sshd-proof: $*"; }

command -v izmachine >/dev/null || fail "izmachine is not on PATH"
command -v docker >/dev/null || fail "docker is not on PATH"
[[ -x "$RUSTORM" ]] || fail "$RUSTORM not built (run 'make build' first)"

mkdir -p "$KEY_DIR"
[[ -f "$KEY" ]] || ssh-keygen -q -t ed25519 -N '' -C rustorm-sshd-proof -f "$KEY"

step "izmachine up sshd-proof"
IZ_ARGS=()
[[ -n "${SSHD_PROOF_IZFILE:-}" ]] && IZ_ARGS=(--izfile "$SSHD_PROOF_IZFILE")
(cd "$ROOT" && izmachine ${IZ_ARGS[@]+"${IZ_ARGS[@]}"} up sshd-proof --format json >/dev/null) \
    || fail "izmachine up sshd-proof failed"
docker exec -u root sshd-proof sh -c 'mkdir -p /run/sshd && (pgrep -x sshd >/dev/null || /usr/sbin/sshd)' \
    || fail "could not start sshd in the sshd-proof container"

SSH_OPTS=(-F /dev/null -o BatchMode=yes -o IdentitiesOnly=yes -i "$KEY"
          -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -p "$PORT")
ssh "${SSH_OPTS[@]}" "tester@$HOST" true \
    || fail "no sshd answers at $HOST:$PORT; if docker runs on another host, forward the port (see the header of this script)"

HOME_DIR="$(mktemp -d "${TMPDIR:-/tmp}/rustorm-sshd-proof.XXXXXX")"
trap '[[ -n "${KEEP_HOME:-}" ]] || rm -rf "$HOME_DIR"' EXIT
mkdir -p "$HOME_DIR/.ssh/config.d"
chmod 700 "$HOME_DIR/.ssh"
cat > "$HOME_DIR/.ssh/config" <<EOF
Include ~/.ssh/config.d/*

Host *
    IdentityFile $KEY
    IdentitiesOnly yes
    StrictHostKeyChecking no
    UserKnownHostsFile /dev/null
    LogLevel ERROR

Host proof
    HostName $HOST
    Port $PORT
    User tester

Host proof-twin
    HostName $HOST
    Port $PORT
    User tester
EOF
cat > "$HOME_DIR/.ssh/config.d/old" <<EOF
Host proof
    HostName $HOST
    Port $PORT
    User wronguser
EOF

expect_line() {
    # expect_line <output> <regex> <what>
    grep -Eq "$2" <<<"$1" || { echo "$1" >&2; fail "expected $3"; }
}

step "cleanup --auth"
out="$(HOME="$HOME_DIR" "$RUSTORM" cleanup --auth --timeout 5 || true)"
expect_line "$out" 'live .*wronguser@.*auth failure' "the live definition to fail auth"
expect_line "$out" 'copy .*tester@.*works' "the copy to work"

step "cleanup --auth --apply"
HOME="$HOME_DIR" "$RUSTORM" cleanup --auth --apply --timeout 5 || true
grep -q 'User tester' "$HOME_DIR/.ssh/config.d/old" || fail "--apply did not take the working copy"

step "ssh through the applied definition"
login="$(ssh -F "$HOME_DIR/.ssh/config.d/old" -o IdentityFile="$KEY" -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o BatchMode=yes \
    proof 'echo login-$(whoami)')"
[[ "$login" == "login-tester" ]] || fail "login through the applied definition printed '$login'"

step "cleanup --fold proof-twin"
HOME="$HOME_DIR" "$RUSTORM" cleanup --fold proof-twin
out="$(HOME="$HOME_DIR" "$RUSTORM" cleanup --no-probe)"
expect_line "$out" '^no duplicates' "no duplicates after the fold"

# ----- automatic resolution (docs/cli.md D39-D41) against the same sshd -----
# auto-5: a host in two files with contradicting users; only one logs in.
# auto-6: contradicting user and port; neither side logs in alone, but the
# merged candidate (the working user from one side, the open port from the
# other) does.
AUTO_HOME="$(mktemp -d "${TMPDIR:-/tmp}/rustorm-sshd-auto.XXXXXX")"
trap '[[ -n "${KEEP_HOME:-}" ]] || rm -rf "$HOME_DIR" "$AUTO_HOME"' EXIT
mkdir -p "$AUTO_HOME/.ssh/config.d"
chmod 700 "$AUTO_HOME/.ssh"
cat > "$AUTO_HOME/.ssh/config" <<CONF
Include ~/.ssh/config.d/*

Host *
    IdentityFile $KEY
    IdentitiesOnly yes
    StrictHostKeyChecking no
    UserKnownHostsFile /dev/null
    LogLevel ERROR
CONF
cat > "$AUTO_HOME/.ssh/config.d/a" <<CONF
Host auto5
    HostName $HOST
    Port $PORT
    User wronguser

Host auto6
    HostName $HOST
    Port 1
    User tester
CONF
cat > "$AUTO_HOME/.ssh/config.d/b" <<CONF
Host auto5
    HostName $HOST
    Port $PORT
    User tester

Host auto6
    HostName $HOST
    Port $PORT
    User wronguser
CONF
# Same modification time on both files, so the tie-break between the merged
# candidates falls to ssh's reading order and the reason is fixed.
touch -t 202601010000 "$AUTO_HOME/.ssh/config.d/a" "$AUTO_HOME/.ssh/config.d/b"
auto_login() {
    # auto_login <host>: a real login through the applied workspace file a
    ssh -F "$AUTO_HOME/.ssh/config.d/a" -o IdentityFile="$KEY" -o IdentitiesOnly=yes \
        -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o BatchMode=yes \
        "$1" 'echo login-$(whoami)'
}

step "auto-5, auto-6: reconcile plans by logging in"
out="$(HOME="$AUTO_HOME" "$RUSTORM" reconcile --timeout 5 || true)"
expect_line "$out" '^auto5: only this one logs in: keeps ~/.ssh/config.d/b \(~/.ssh/config.d/a: auth failure\)' \
    "auto5 to resolve to the side that logs in"
expect_line "$out" '^auto6: merged definition logs in: Port from ~/.ssh/config.d/b, the rest from ~/.ssh/config.d/a' \
    "auto6 to resolve to the merged candidate"
expect_line "$out" '^2 resolved automatically, 0 need you\.$' "both resolved"
grep -q 'User wronguser' "$AUTO_HOME/.ssh/config.d/a" || fail "the plan wrote without --apply"

step "auto-5, auto-6: reconcile --apply"
HOME="$AUTO_HOME" "$RUSTORM" reconcile --apply --timeout 5 || fail "reconcile --apply failed"
[[ "$(auto_login auto5)" == "login-tester" ]] || fail "auto5 does not log in after --apply"
[[ "$(auto_login auto6)" == "login-tester" ]] || fail "auto6 does not log in after --apply"
out="$(HOME="$AUTO_HOME" "$RUSTORM" reconcile --list || true)"
expect_line "$out" '^0 conflicts, 0 identical' "no pair left after --apply"

step "passed (stop the container with: docker stop sshd-proof)"
