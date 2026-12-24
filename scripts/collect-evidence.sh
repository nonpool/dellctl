#!/bin/bash
set -euo pipefail
APP="${1:-/Applications/DDPM/DDPM.app}"
OUT="${2:-research/evidence}"
mkdir -p "$OUT"
/usr/bin/plutil -p "$APP/Contents/Info.plist" > "$OUT/app-info.txt"
/usr/bin/shasum -a 256 "$APP/Contents/MacOS/DDPM" > "$OUT/sha256.txt"
/usr/bin/otool -arch arm64 -ov "$APP/Contents/MacOS/DDPM" > "$OUT/objc.txt"
/usr/bin/xcrun llvm-objdump --macho --arch=arm64 --disassemble --no-show-raw-insn \
    "$APP/Contents/MacOS/DDPM" > "$OUT/arm64.asm"
/usr/bin/xcrun llvm-objdump --macho --arch=arm64 --section=__objc_stubs \
    "$APP/Contents/MacOS/DDPM" > "$OUT/objc-stubs.asm"
printf 'Static evidence collected in %s. No target code was executed.\n' "$OUT"
