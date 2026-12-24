#!/bin/bash
set -euo pipefail
BIN="${1:-target/release/dellctl}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
export DELLCTL_CONFIG="$TMP/hotkeys.json"
"$BIN" --help > "$TMP/help"
"$BIN" --version
"$BIN" hotkeys list --json > "$TMP/config.json"
jq -e '.version == 1 and .bindings == []' "$TMP/config.json" >/dev/null
expect_failure() {
    if "$BIN" "$@" > "$TMP/stdout" 2> "$TMP/stderr"; then
        printf 'Unexpected success: %s\n' "$*" >&2
        exit 1
    fi
    test -s "$TMP/stderr"
}
expect_failure unknown
expect_failure list --monitr anything
expect_failure list --dry-run
expect_failure list --brief --refresh
expect_failure status --brief
expect_failure inc brightness 0
expect_failure increase contrast 101
expect_failure dec brightness -5
expect_failure decrease contrast bad
expect_failure inc auto-brightness
expect_failure increase
expect_failure inc brightness 5 extra
expect_failure set brightness 10 --dry-run
expect_failure hotkeys bind --key ctrl+1 --monitor x
expect_failure hotkeys unbind --key ctrl+ctrl+a
expect_failure hotkeys check
printf 'CLI smoke checks passed.\n'
