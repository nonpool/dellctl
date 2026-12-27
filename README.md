# dellctl

Rust 实现的 Dell 显示器 CLI，支持 **Apple Silicon macOS** 和 **Windows**。
从 DDPM 还原协议后独立实现，不调用 DDPM 命令行、不加载 Dell SDK，
不需要 DDPM 运行，也不修改 DDPM。当前版本 `0.3.1`。

| 平台 | 后端 | 验证范围 |
| --- | --- | --- |
| macOS / Apple Silicon | Rust FFI → IOKit / IOAVService DDC/CI | 本机 U2723QE、U2725QE 实机验证 |
| Windows 10/11 / x64 | Rust → Dxva2 / SetupAPI / User32 | GitHub Windows runner 原生构建、测试、解压执行通过；DDC 实机验收待执行 |

Windows 后端已通过云端原生构建和无硬件测试，但不能代替连接 Dell 显示器的实机测试。
macOS 的 IOAVService 是私有 API，不支持 Intel Mac。USB-only、DisplayLink、
PBP/PIP、USB KVM 关联和固件升级不在实现范围。

macOS 已验证 USB-C → U2725QE → 下游 U2723QE 的连接方式。写入前按 DDPM
的序列清理 DDC 通信状态，修复下游屏幕能读取但设置亮度不生效的问题。
仍要求每台显示器有独立可访问的 IOAVService，不代表支持所有 MST/菊花链拓扑。

## 构建

不想安装 Rust 可直接在 [Releases](https://github.com/nonpool/dellctl/releases) 下载 macOS Apple Silicon / Windows x64
可执行压缩包和 `SHA256SUMS`。解压、校验及未签名提示见
[下载运行说明](docs/DOWNLOADS.md)。

需要 Rust stable（最低 1.88）。macOS 另需 Xcode Command Line Tools。

```sh
make build
./bin/dellctl list
make test
make install  # 可选，安装到 ~/.local/bin
```

也可直接 `cargo build --release --locked`，程序位于 `target/release/dellctl`。
`make` 默认使用 `~/.cargo/bin/cargo`，其他路径用 `make CARGO=cargo build`。
Swift / C 旧实现保留在 `Sources/`、`tests/DellCoreTests/`、`Package.swift` 作为历史参考，
**当前构建完全不使用它们**。Rust 代码在 `src/`，测试在 `tests/`。

Windows 安装 Rust MSVC 工具链和 Visual Studio C++ Build Tools 后：

```powershell
cargo build --release --locked --target x86_64-pc-windows-msvc
cargo test --locked --target x86_64-pc-windows-msvc
.\target\x86_64-pc-windows-msvc\release\dellctl.exe list --json
```

详细步骤见 [Windows 构建和实机验收](research/WINDOWS.md)。
[CI 工作流](.github/workflows/rust.yml) 在分支 push / PR 时测试，
推送与 Cargo 版本一致的 `v*` tag 时自动构建并发布两平台资产。
详见 [发布说明](docs/RELEASING.md)。

## 查询与控制

显示器 OSD 必须开启 DDC/CI。通信不稳定时退出 DDPM、Lumen 等其他控制器；
本程序的进程锁只能协调当前用户的 `dellctl` 实例。

```sh
./bin/dellctl list --json
./bin/dellctl status --monitor U2725QE --json
./bin/dellctl inputs --monitor U2725QE
./bin/dellctl capabilities --monitor U2725QE
./bin/dellctl doctor

./bin/dellctl set brightness 40 --monitor U2723QE
./bin/dellctl set contrast 60 --monitor U2723QE
./bin/dellctl set auto-brightness off --monitor U2725QE
./bin/dellctl set auto-brightness on --monitor U2725QE

# 默认步长 5 个百分点；inc/dec 是简写
./bin/dellctl increase brightness --monitor U2723QE
./bin/dellctl decrease contrast 3 --monitor U2723QE
./bin/dellctl inc brightness 1 --monitor U2723QE
./bin/dellctl dec brightness 1 --monitor U2723QE
```

`--monitor` 接受型号、EDID 文本序列号或 `MODEL:SERIAL`，多个匹配时拒绝操作。
所有增减以刚读取的值为基准，步长 1–100 个百分点：
50 增加 5 得到 55，不是 52.5。最大值不是 100 时按实际范围换算，
最小移动一个硬件刻度，越界限制在 0 / 最大值。已在边界时不重复写入。
读、改、写、回读在同一进程锁内完成，**不会自动关闭自动亮度**。

绝对设置使用 0–100 的百分比。亮度、对比度和自动亮度写入后必须回读确认；
HDR、预设、传感器或其他控制器导致读值不同，会报错而非宣称成功。
自动亮度使用 DDPM 的能力门控和位运算，不对所有 Dell 型号盲写 `0x66`。

`list` / `status` / `inputs` 支持 JSON，保留旧版 schema。
`status --json` 仍返回单元素数组。状态分别表达 `ok`、`unsupported`、
`unknown`、`error`，不把失败伪装成 0 / false。列表允许部分字段失败，
脚本须检查字段 `state` 和 `capabilityError`，不能仅看退出码。
无显示器时列表为 `[]`。控制失败非零退出（运行时错误 1，参数错误 2）。
完整状态为逐项查询，不是同一瞬间的原子快照。

## 缓存与速度

```sh
./bin/dellctl list --brief --json     # 仅身份枚举，不读取 VCP
./bin/dellctl list --timings          # 分项耗时在 stderr，JSON 在 stdout
./bin/dellctl list --refresh          # 忽略并更新能力缓存
./bin/dellctl status --monitor U2725QE --refresh --json
```

只缓存能力串，24 小时有效。亮度、对比度、输入源和自动亮度状态每次实时读取。
缓存绑定 EDID 摘要、连接标识和系统启动标识；过期、损坏、身份或启动标识变化
会失效，取不到启动标识则禁用缓存。缓存写入失败不影响查询。
JSON 的 `capabilitiesSource` 为 `cache` / `display`。
自动亮度、切源和绑定快捷键的能力校验直接读取硬件，不依赖缓存。

macOS 缓存目录为 `~/.cache/dellctl/capabilities-rust/`，
Windows 为 `%LOCALAPPDATA%\dellctl\capabilities-rust\`。
旧 Swift 缓存保留但不复用，首次 Rust 查询重新读取。
macOS 使用 IORegistry ID，Windows 使用 GDI 设备名 + monitor interface path。
Windows 同一端口重插未必改变标识，固件或拓扑变化后可用 `--refresh`。

本轮 Rust release、两屏、无锁竞争的单次样本：

| 查询 | 耗时 |
| --- | --- |
| `list --refresh --json --timings` | 8.20 秒 |
| 缓存命中的完整 `list --json --timings` | 1.45 秒 |
| `list --brief --json --timings` | 0.01 秒 |

能力串读取分别约 2.77 / 3.99 秒，状态单项约 0.20 秒。
换 Rust 不会消除硬件等待；优化来自减少重复 I/O，而非语言本身。

## 输入源

```sh
./bin/dellctl input hdmi1 --monitor U2725QE --dry-run
./bin/dellctl input hdmi1 --monitor U2725QE
./bin/dellctl input thunderbolt --monitor U2725QE
./bin/dellctl input usbc --monitor U2723QE
```

本机 U2725QE 声明 `thunderbolt`、`dp1`、`hdmi1`，U2723QE 声明
`usbc`、`dp1`、`hdmi1`。也接受 `0x19` 等值，但必须出现在能力串中。
切源只报告 `sent`：切到其他电脑后，当前电脑的 DDC 通路可能消失，
**不能保证快捷键能切回来**。预备 OSD 或另一台电脑的控制方式。
仅保留 USB 线不代表本实现仍能通信。

## 全局快捷键

```sh
./bin/dellctl hotkeys bind --key ctrl+alt+cmd+1 --monitor U2725QE --input hdmi1
./bin/dellctl hotkeys bind --key ctrl+alt+cmd+2 --monitor U2725QE --input thunderbolt
./bin/dellctl hotkeys bind --key ctrl+alt+cmd+i --monitor U2725QE --cycle thunderbolt,hdmi1,dp1
./bin/dellctl hotkeys list --json
./bin/dellctl hotkeys check
./bin/dellctl hotkeys run
./bin/dellctl hotkeys unbind --key ctrl+alt+cmd+1
```

使用 `global-hotkey` 对接 macOS Carbon / Windows RegisterHotKey，不是键盘监听器。
`bind` 仅保存配置，不切源；`check` 注册后立即释放，检查冲突；`run` 前台监听。
`check` 只能检测系统 API 拒绝的冲突，不保证组合键不被其他应用拦截。
同一用户只允许一个 Rust 监听器，运行中需先停止再执行 `check`。
Windows 建议 `ctrl+alt+1`；`cmd` / `win` 均映射 Windows 键，
规范化配置保留 `cmd`，Windows 的 F12 不允许注册。字母数字和常见功能键跨平台，
标点在不同键盘布局上的映射需实测。

小键盘数字使用 `numpad0` 到 `numpad9`，与主键盘数字分开。Windows 下请打开 Num Lock。
以下命令让 Ctrl+Alt+小键盘 0 在 DP1 和 Thunderbolt 之间循环切换。
安装后立即监听，以后每次登录自动启动，只有按键时才切源。

```powershell
.\bin\dellctl.exe hotkeys bind --key ctrl+alt+numpad0 --monitor U2725QE --cycle dp1,thunderbolt
.\bin\dellctl.exe hotkeys check
.\bin\dellctl.exe hotkeys install
```

配置仍为 version 1 的 `key/monitor/inputs` 格式，旧配置无需转换。
保存稳定型号+序列号，每次触发重新枚举，忙碌时忽略按键，不积压切换。
修改配置后重启监听进程，或再次执行 `hotkeys install`。

```sh
./bin/dellctl hotkeys install
./bin/dellctl hotkeys uninstall
```

先把程序放到稳定位置。安装会立即启动，卸载停止服务但保留绑定：

| 项目 | macOS | Windows |
| --- | --- | --- |
| 配置 | `~/.config/dellctl/hotkeys.json` | 优先使用已存在的 `%LOCALAPPDATA%\dellctl\hotkeys.json`，否则使用 `%APPDATA%\dellctl\hotkeys.json` |
| 自启动 | `~/Library/LaunchAgents/local.dellctl.hotkeys.plist` | 当前用户计划任务 `dellctl-hotkeys-<用户摘要>` |
| 日志 | `~/Library/Logs/dellctl/hotkeys.log` | `%LOCALAPPDATA%\dellctl\logs\hotkeys.log` |

均可使用环境变量 `DELLCTL_CONFIG` 或 `--config PATH`，命令行优先。
自启动固定安装时的配置绝对路径。日志不自动轮转。
Windows 任务使用 InteractiveToken / LeastPrivilege，仅登录的用户会话，不是系统服务。

## 验证

```sh
make test
cargo clippy --locked --all-targets -- -D warnings
bash scripts/hardware-check.sh ./bin/dellctl U2723QE
# 下列暂时修改硬件，退出时尝试恢复测试前的状态
bash scripts/hardware-check.sh ./bin/dellctl U2723QE --relative
bash scripts/hardware-check.sh ./bin/dellctl U2725QE --write
```

拔线、断电、强制杀进程时无法保证恢复，测试前记录 OSD 原值。
自动亮度开启时亮度会动态变化，恢复的是自动模式，不是强制历史亮度。
结果及未覆盖项见 [Rust 验证记录](research/RUST_VALIDATION.md)；
协议与 REA/LLVM 证据见 [逆向记录](research/REVERSE_ENGINEERING.md)。
