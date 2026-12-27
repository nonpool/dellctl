## Changes in 0.3.1

- Fix macOS DDC writes to downstream displays by applying DDPM's pre-write
  clearing sequence. Verified brightness set/increase/decrease on
  Mac USB-C -> U2725QE -> U2723QE, with original settings restored.
- Keep live status reads, capability caching and write readback verification.
  The fix adds approximately 180ms of waiting per macOS write, not per read.
- Include changes since 0.3.0: numpad hotkeys, Windows hotkey startup-at-login
  fixes, Windows DDC read retries and unsupported NVIDIA MST detection.
- Add regression coverage for clearing packets, write ordering and errors.

The macOS fix requires an independently accessible IOAVService for each display;
it does not imply support for all daisy-chain/MST topologies. Windows monitor
hardware testing remains separate from CI build and smoke-test validation.

## Downloads

- Apple Silicon, macOS 13+: `dellctl-<version>-aarch64-apple-darwin.tar.gz`
- Windows 10/11 x64: `dellctl-<version>-x86_64-pc-windows-msvc.zip`
- Verify your download against `SHA256SUMS`.

Extract the archive, then run `dellctl --version` and `dellctl list`
(`.\dellctl.exe` in Windows PowerShell). No Rust toolchain or Dell SDK is needed.
Windows builds include the static CRT. Enable DDC/CI in your monitor's OSD.

These executables are not Developer ID notarized or Authenticode signed.
See `docs/DOWNLOADS.md` in the repository or archive for verification and OS security prompts.
Intel Macs, USB-only control and DisplayLink are not supported.
CI tests do not replace hardware testing on your monitor and video connection.
