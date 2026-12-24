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
