#!/bin/bash
# Explicitly opt in: temporarily change one level by 1%, then restore it.
set -euo pipefail
BIN="${1:-target/release/dellctl}"
MONITOR="${2:?Specify a monitor serial or model}"
MODE="${3:-read-only}"
SNAPSHOT="$("$BIN" status --monitor "$MONITOR" --json)"
printf '%s\n' "$SNAPSHOT"
if [ "$MODE" != "--write" ] && [ "$MODE" != "--relative" ]; then exit 0; fi
command -v jq >/dev/null
BR="$(printf '%s' "$SNAPSHOT" | jq -er '.[0].brightness | select(.state=="ok" and .maximum==100) | .current')"
CR="$(printf '%s' "$SNAPSHOT" | jq -er '.[0].contrast | select(.state=="ok" and .maximum==100) | .current')"
printf '%s' "$SNAPSHOT" | jq -e '.[0].autoBrightness.state | . == "ok" or . == "unsupported"' >/dev/null
AUTO="$(printf '%s' "$SNAPSHOT" | jq -r '.[0].autoBrightness | if .state=="ok" then (if .enabled then "on" else "off" end) else "unsupported" end')"
restore() {
    local failed=0
    if [ "$AUTO" != unsupported ]; then "$BIN" set auto-brightness "$AUTO" --monitor "$MONITOR" || failed=1; fi
    if [ "$AUTO" != on ]; then "$BIN" set brightness "$BR" --monitor "$MONITOR" || failed=1; fi
    "$BIN" set contrast "$CR" --monitor "$MONITOR" || failed=1
    if [ "$failed" -ne 0 ]; then
        printf 'RESTORATION FAILED; restore the recorded values with OSD.\n' >&2
        exit 1
    fi
}
trap restore EXIT
if [ "$MODE" == "--relative" ]; then
    if [ "$AUTO" == on ]; then
        printf 'Relative brightness test requires auto brightness off; refusing to change it.\n' >&2
        trap - EXIT
        exit 1
    fi
    for FEATURE in brightness contrast; do
        if [ "$FEATURE" == brightness ]; then VALUE="$BR"; else VALUE="$CR"; fi
        if [ "$VALUE" -lt 100 ]; then
            "$BIN" increase "$FEATURE" 1 --monitor "$MONITOR"
            "$BIN" decrease "$FEATURE" 1 --monitor "$MONITOR"
        else
            "$BIN" dec "$FEATURE" 1 --monitor "$MONITOR"
            "$BIN" inc "$FEATURE" 1 --monitor "$MONITOR"
        fi
    done
    FINAL="$("$BIN" status --monitor "$MONITOR" --json)"
    printf '%s' "$FINAL" | jq -e --argjson br "$BR" --argjson cr "$CR" \
        '.[0].brightness.current == $br and .[0].contrast.current == $cr' >/dev/null
    printf 'Relative adjustments verified; original brightness/contrast restored.\n'
    exit 0
fi
if [ "$AUTO" == on ]; then
    "$BIN" set auto-brightness off --monitor "$MONITOR"
    "$BIN" set auto-brightness on --monitor "$MONITOR"
else
    NEXT=$((BR < 100 ? BR + 1 : BR - 1))
    "$BIN" set brightness "$NEXT" --monitor "$MONITOR"
    "$BIN" set brightness "$BR" --monitor "$MONITOR"
fi
NEXT=$((CR < 100 ? CR + 1 : CR - 1))
"$BIN" set contrast "$NEXT" --monitor "$MONITOR"
"$BIN" set contrast "$CR" --monitor "$MONITOR"
printf 'Hardware writes verified; restoring original settings.\n'
