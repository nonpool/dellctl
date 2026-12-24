# 发布版本

## 触发条件

普通分支 push、pull request 和手动运行只执行 CI，并保存 14 天的构建资产。
**仅推送 `v*` tag 时自动创建 GitHub Release**，例如 `v0.3.0`。
tag 必须与 `Cargo.toml` 的版本完全一致，错误版本会在构建前失败。
预发布版本如 `v0.4.0-rc.1` 自动标记为 prerelease。

```sh
# 先修改 Cargo.toml version，并通过 cargo check 更新 Cargo.lock
cargo check
git add Cargo.toml Cargo.lock
git commit -m "Release 0.4.0"
git push origin main
git tag -a v0.4.0 -m "dellctl 0.4.0"
git push origin v0.4.0
```

首个版本已有正确 version 时无需空提交，直接创建对应 tag。
不要重写已经公开发布的 tag；修复代码或资产应递增版本。

## 发布流程

1. macOS 15 ARM64 和 Windows Server 2022 x64 原生 runner 并行构建。
2. 验证 tag、格式、Clippy、Rust 测试及发布脚本测试。
3. `--locked` release 构建，Windows 使用静态 CRT，macOS 最低部署目标 13.0。
4. 检查二进制版本和架构，打包，然后从压缩包解压执行 `--version`。
5. 上传两平台 archive 及各自 SHA-256 文件到本次 workflow 的 artifacts。
6. 仅在两平台都成功时，下载并校验完整资产集，生成合并的 `SHA256SUMS`。
7. 创建草稿 Release，上传三个文件，全部成功后发布草稿。

发布任务单独持有 `contents: write`；测试/构建任务只有读取权限，
PR 或普通分支工作流没有发布权限。不需要设置个人访问令牌，
使用 GitHub 自动提供的 `GITHUB_TOKEN`。

若上传中途失败，Release 留在草稿，可重跑失败任务。
草稿资产可以覆盖重传；已发布 Release 拒绝覆盖，避免同一个 tag 的下载内容变化。
私有仓库的 Actions 配额、组织策略或仓库禁用 Actions 可能阻止执行，应在仓库设置检查。

## 本地验证

需要 Node.js 22+、Rust 和 `actionlint`：

```sh
node --test scripts/release.test.mjs
node scripts/release.mjs validate
actionlint .github/workflows/rust.yml
MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --release --locked --target aarch64-apple-darwin
node scripts/release.mjs package aarch64-apple-darwin
```

Windows 使用 PowerShell 7 (`pwsh`) 打包，在 Windows 上：

```powershell
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release --locked --target x86_64-pc-windows-msvc
node scripts/release.mjs package x86_64-pc-windows-msvc
```

`dist/` 不提交 Git。下载说明和未签名二进制的系统提示见 [DOWNLOADS.md](DOWNLOADS.md)。
当前没有 Developer ID 公证、Authenticode 签名或 Windows ARM64 资产。
