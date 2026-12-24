# 下载和运行

在 GitHub 仓库的 **Releases** 页面下载对应系统的资产，不是自动生成的
“Source code” 压缩包。私有仓库需要先登录有访问权限的 GitHub 账号。

| 平台 | 文件 |
| --- | --- |
| macOS 13+ / Apple Silicon | `dellctl-<版本>-aarch64-apple-darwin.tar.gz` |
| Windows 10/11 / x64 | `dellctl-<版本>-x86_64-pc-windows-msvc.zip` |
| SHA-256 校验 | `SHA256SUMS` |

不提供 Intel Mac 版本，因为当前 IOAV 后端不支持 Intel Mac。
Windows 版本使用静态 CRT，不需要另外安装 Rust 或 Visual C++ Runtime。
两平台仍需显卡/视频链路支持 DDC/CI，并在显示器 OSD 开启 DDC/CI。

## macOS

以 `v0.3.0` 为例，下载压缩包和 `SHA256SUMS` 后：

```sh
shasum -a 256 dellctl-0.3.0-aarch64-apple-darwin.tar.gz
# 将输出与 SHA256SUMS 的同名一行比较
tar -xzf dellctl-0.3.0-aarch64-apple-darwin.tar.gz
cd dellctl-0.3.0-aarch64-apple-darwin
./dellctl --version
./dellctl list
mkdir -p "$HOME/.local/bin"
install -m 755 dellctl "$HOME/.local/bin/dellctl"
```

二进制未使用 Apple Developer ID 签名或公证。浏览器下载后，macOS 可能阻止运行。
先核对来源和校验值，再通过系统设置的“隐私与安全性”允许该文件；
也可只对已核验的这个文件移除下载隔离标记：

```sh
xattr -d com.apple.quarantine ./dellctl
```

若文件没有隔离标记，此命令会报属性不存在，无需处理。
**不需要关闭 Gatekeeper 或 SIP**。

## Windows

下载 ZIP 和 `SHA256SUMS`，在 PowerShell：

```powershell
Get-FileHash .\dellctl-0.3.0-x86_64-pc-windows-msvc.zip -Algorithm SHA256
# 与 SHA256SUMS 的同名一行比较
Expand-Archive .\dellctl-0.3.0-x86_64-pc-windows-msvc.zip -DestinationPath .
cd .\dellctl-0.3.0-x86_64-pc-windows-msvc
.\dellctl.exe --version
.\dellctl.exe list
```

二进制没有 Authenticode 商业代码签名，SmartScreen 可能提示未知发布者；
确认来自你的仓库并核对校验值后再运行，不要全局关闭安全检查。
安装到稳定目录并加入用户 PATH 后再运行 `hotkeys install`，避免任务引用临时下载目录。

## 使用与更新

```sh
dellctl list --brief
dellctl status --monitor U2723QE
dellctl inc brightness 5 --monitor U2723QE
dellctl dec contrast 5 --monitor U2723QE
```

完整命令见仓库 README。CI 只证明原生编译、自动测试、打包和解压执行成功，
不代表云端机器验证过真实 Dell 显示器。首次使用请先只读查询，再做可恢复的写测试。

更新前停止 `hotkeys run`；已安装自启动时先 `hotkeys uninstall`，
替换程序后再 `hotkeys install`。这些命令不会删除快捷键配置。
