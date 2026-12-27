# Rust 0.3.0 验证记录

## 构建和自动测试

本机 Apple Silicon macOS，Rust 1.100.1，目标 `aarch64-apple-darwin`。
`make build` 生成 `bin/dellctl`，版本输出 `dellctl 0.3.0`。
`otool -L bin/dellctl` 仅显示 Apple 系统框架及系统运行库，无 Dell SDK 或 Swift 运行库。

已通过：

- `make test`：26 项核心测试 + 1 项二进制 smoke 测试，共 27 项；
  另通过 `scripts/smoke.sh` 参数错误和配置兼容检查。
- `cargo fmt --check`。
- `cargo clippy --locked --all-targets -- -D warnings`。
- `cargo check --locked --all-targets --target x86_64-pc-windows-msvc`。
- `cargo clippy --locked --all-targets --target x86_64-pc-windows-msvc -- -D warnings`。
- `bash -n scripts/hardware-check.sh scripts/smoke.sh`。

测试包括 DDC 校验和、错包、EDID、能力门控、自动亮度所有 16 位组合、
百分比换算和边界、失败时不写入、回读不一致、能力缓存损坏/过期/身份变化、
配置兼容、输入循环、型号歧义、Windows 映射歧义拒绝、任务 XML/路径转义、
锁等待和重复监听器拒绝。自动测试不需要显示器。

## macOS 实机

读取到：

| 身份 | 亮度 | 对比度 | 自动亮度 | 输入 |
| --- | --- | --- | --- | --- |
| DELL U2723QE:H5KR7H3 | 40/100 | 60/100 | unsupported | HDMI1，raw 0x1111 |
| DELL U2725QE:73KM934 | 40/100，动态 | 60/100 | on，raw 0x42 | Thunderbolt，raw 0x1919 |

这是本轮测试前的实时样本，不是固定默认值。写测试在开始时重新快照：

- U2723QE：相对亮度 40→41→40，对比度 60→61→60；逐次回读确认并恢复。
- U2725QE：自动亮度 on→off→on，raw 0x42→0x41→0x42；
  对比度 60→61→60，回读确认并恢复。保留自动模式，不强制历史亮度。
- U2723QE：向当前已激活的 HDMI1 发送输入命令。未切到其他电脑。
- 独立配置 `research/evidence/rust-hotkeys.json`：
  绑定解析并保存完整身份，注册/释放成功。
- LaunchAgent 安装后 `launchctl print` 显示 `state=running`，
  日志显示 `Listening for 1 hotkeys`；重复监听检查被锁拒绝。
  测试后卸载服务，保留测试配置，没有修改用户默认快捷键配置。

macOS Carbon 可能允许不同进程注册同一组合键，因此 `check` 是 API 注册检查，
不保证绝无其他应用拦截；本实现另外保证当前用户只有一个 Rust 监听器。

## 性能

release 两屏、无锁竞争，`/usr/bin/time -p` 单次样本：

| 命令 | 进程总耗时 | 关键分项 |
| --- | --- | --- |
| `list --refresh --json --timings` | 8.20 秒 | 能力串 2.77 / 3.99 秒 |
| `list --json --timings`，缓存命中 | 1.45 秒 | 能力缓存约 0.000 秒 |
| `list --brief --json --timings`，重复运行 | 0.01 秒 | 枚举约 0.012 秒 |

首次启动 brief 的外部计时曾为 0.31 秒；上表是重复运行的结果。
状态单项仍约 0.20 秒。没有缩短从 DDPM 还原的可靠性等待；
优化来自只缓存能力串，状态仍实时读取。硬件重试、其他控制器和锁竞争会改变耗时。

## 尚未验证

- Windows 硬件 DDC、实际快捷键及计划任务。原生编译不能证明这些通过。
- Windows PowerShell 硬件脚本实际执行；语法解析已在后续 CI 通过。
- 真实用户按键触发、跨电脑切源后的回切通路、长期休眠/唤醒和热插拔压力测试。
- Intel Mac、其他 Dell 型号、不同固件、DisplayLink、USB-only 和复杂镜像拓扑。

Windows 后端使用公开 Dxva2 API，并复用已还原的协议语义；没有进行 Windows DDPM
动态逆向。如果 DDPM 可用而标准 API 不可用，应在目标机器继续分析实际传输。
Windows 构建及硬件验收步骤见 [WINDOWS.md](WINDOWS.md)。

## macOS 菊花链修复验证

后续连接改为 Mac USB-C → U2725QE → U2723QE，两台各有独立 IOAVService。
原实现能读取下游 U2723QE，但亮度写入后仍读到旧值。补齐 DDPM 的三次
Get VCP `0x00` 写前清理后，release CLI 在此拓扑实测通过：

- U2723QE 绝对亮度：100→99→100，每次命令回读确认，并用独立 status 再确认。
- U2723QE 相对亮度：`dec brightness 1` 到 99，`inc brightness 1` 回到 100；
  每步独立 status 再确认，退出时恢复并确认测试前的 100。
- 两屏最终快照与初始快照一致：U2723QE 对比度 100、自动亮度 unsupported、
  输入 USB-C；U2725QE 对比度 80、自动亮度 on/raw 0x42、输入 Thunderbolt。
  未向上游屏幕发送设置命令，也未切换任何输入源。
- 缓存命中的 `list --json --timings` 为 1.437 秒；只读和缓存路径没有修改。
- `make test`：31 项 Rust 测试及 shell smoke 通过；`cargo fmt --check`、
  `cargo clippy --locked --all-targets -- -D warnings` 通过。
  新测试检查清理包校验和、清理/设置/等待顺序及任一步发送失败立即停止。

DDPM 在测试时仍运行。以上只验证当前两屏拓扑，不扩大到所有 MST/菊花链、
休眠唤醒或并发控制场景。静态地址与数据包证据见
[逆向记录](REVERSE_ENGINEERING.md#rust-macos-下游显示器写入修复)。

## 发布流水线补充

后续 [GitHub CI](https://github.com/nonpool/dellctl/actions/runs/51599889294)
已在 macOS ARM64 / Windows x64 原生 runner 完成构建、Clippy、27 项 Rust 测试、
4 项发布工具测试、打包及解压执行 `--version`。Windows 使用静态 CRT；
PowerShell 硬件测试脚本也通过语法解析。此结果补足 Windows 原生链接和无硬件运行验证，
不改变上述硬件测试边界。
