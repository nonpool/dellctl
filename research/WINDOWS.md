# Windows 构建与实机验收

## 实现状态

0.3.0 已实现 Rust Windows 后端，共享 CLI、JSON、能力解析、自动亮度位操作、
增减、缓存、配置和测试。macOS 使用 IOAV，Windows 使用 Dxva2；不必先重新逆向
整个 Windows DDPM，已有协议是显示器接收的 VCP，不依赖客户端操作系统。

已在 GitHub Windows runner 完成 x64 原生构建、Clippy、27 项 Rust 测试、
PowerShell 硬件脚本语法检查，以及 release ZIP 解压后执行版本命令。
[首次通过的 CI](https://github.com/nonpool/dellctl/actions/runs/51599889294)。
Windows x64 GNU/LLVM 只读实测中，RTX 2080 Ti 的 MST 串联配置能枚举两台屏幕。
U2725QE 可读取 VCP 和能力串，U2723QE 返回 I²C 发送错误。写入、快捷键和计划任务仍待验收。

| 功能 | Windows 实现 |
| --- | --- |
| 枚举 | EnumDisplayMonitors → GDI 设备 → active monitor interface |
| 身份 | SetupAPI 精确打开 interface → 硬件注册表 EDID → 校验 DEL、型号、序列号 |
| 物理句柄 | GetPhysicalMonitorsFromHMONITOR；RAII DestroyPhysicalMonitor |
| VCP | GetVCPFeatureAndVCPFeatureReply / SetVCPFeature |
| 能力串 | GetCapabilitiesStringLength / CapabilitiesRequestAndCapabilitiesReply |
| 快捷键 | global-hotkey → RegisterHotKey / WM_HOTKEY |
| 互斥 | 当前用户缓存目录内的 Windows 文件锁 |
| 登录启动 | 当前用户、InteractiveToken、LeastPrivilege 的计划任务 |

只接受一个 logical HMONITOR 对应一个活动 monitor interface 和一个 physical handle。
不靠友好名称或数组位置猜测身份；镜像、克隆或无法唯一关联的拓扑会跳过并在
stderr 警告。优先使用扩展桌面和直连显示器。同型号多台使用完整 `MODEL:SERIAL`。

## 原生构建

1. 安装 [Rust](https://www.rust-lang.org/tools/install) stable（最低 1.88）。
2. 安装 Visual Studio 2022 Build Tools 的 “Desktop development with C++” 工作负载，
   包含 MSVC 和 Windows 10/11 SDK。
3. 重新打开 PowerShell，在项目目录执行：

```powershell
rustup default stable-x86_64-pc-windows-msvc
rustup component add rustfmt clippy
cargo fmt --check
cargo test --locked --target x86_64-pc-windows-msvc
cargo clippy --locked --all-targets --target x86_64-pc-windows-msvc -- -D warnings
cargo build --release --locked --target x86_64-pc-windows-msvc
$bin = (Resolve-Path .\target\x86_64-pc-windows-msvc\release\dellctl.exe).Path
& $bin --version
& $bin doctor
```

测试不访问硬件、不注册真实快捷键、不安装任务。普通控制不需管理员权限，
企业组策略可能禁止创建任务，此时 `hotkeys install` 会报错。
把 `.exe` 放到稳定目录后再安装自启动，例如 `$env:LOCALAPPDATA\Programs\dellctl\`。
源码与 `Cargo.lock` 即可构建，不需要 Dell DLL 或 Swift。

macOS 上只能做不链接的交叉检查：

```sh
rustup target add x86_64-pc-windows-msvc
cargo check --locked --all-targets --target x86_64-pc-windows-msvc
```

这一步不生成可供验收的 `.exe`；最终构建在 Windows 或原生 CI 上进行。

## 只读验收

在本地登录的 Windows 桌面，将显示器通过 HDMI / DP / USB-C 视频直连，
开启 OSD 的 DDC/CI，暂时退出其他控制器。RDP 或无 DDC 透传的虚拟机不能代替实机。

```powershell
& $bin list --brief --json --timings
& $bin list --refresh --json --timings
& $bin list --json --timings
& $bin status --monitor U2725QE --json
& $bin inputs --monitor U2725QE --json
& $bin capabilities --monitor U2725QE
& $bin input hdmi1 --monitor U2725QE --dry-run
```

- 型号、序列号、输入源应与 OSD 对应，无错误关联。
- U2723QE 自动亮度为 `unsupported`；U2725QE 是否支持以实际固件能力串为准。
- 首次/刷新 `capabilitiesSource=display`，随后 `cache`。
- 手动通过 OSD 改变亮度，下一次查询立即读到新值，不受能力缓存影响。
- `--brief` 不包含未读取的亮度字段，速度快于完整查询。
- 耗时在 stderr，不破坏 stdout JSON；检查每个字段 `state`，不只看退出码。

缓存绑定 EDID、GDI/interface 标识和可选系统启动 GUID。GUID 通过动态查询
`NtQuerySystemInformation(SystemBootEnvironmentInformation)` 获取，失败就禁用缓存。
同端口重插可能保留 Windows 路径，不能承诺每次重插自动失效；
改变固件/拓扑后执行 `--refresh`。

## 写入和增减

先记录原值，保持屏幕醒着，不拔线。脚本默认只读：

```powershell
.\scripts\hardware-check.ps1 -Bin $bin -Monitor U2723QE
.\scripts\hardware-check.ps1 -Bin $bin -Monitor U2723QE -Mode Relative
.\scripts\hardware-check.ps1 -Bin $bin -Monitor U2725QE -Mode Write
```

脚本要求最大值 100，每次只调整 1，`try/finally` 恢复测试前的状态，
恢复失败明确报错。Relative 在自动亮度开启时拒绝测试；Write 对支持的自动亮度
切换一次再恢复，并验证对比度。自动亮度开启时不强制恢复动态的历史亮度值。
断电、拔线、强制终止仍可能导致恢复失败，应预备 OSD 手动恢复。

```powershell
& $bin inc brightness 1 --monitor U2723QE
& $bin dec brightness 1 --monitor U2723QE
& $bin decrease contrast 0 --monitor U2723QE  # 应参数错误，不访问硬件
```

人工设置边界后，确认继续增减不越界。两进程并发增减应等待锁，同一用户两次 +1
不能丢失一次；结束后恢复原值。其他控制器不受本程序锁保护。

## 输入源及快捷键

先对当前已激活输入源写入，确认能力门控、`sent` 输出和 OSD 状态。再用独立配置测试：

```powershell
$oldConfig = $env:DELLCTL_CONFIG
$env:DELLCTL_CONFIG = Join-Path $env:TEMP "dellctl-acceptance-hotkeys.json"
& $bin hotkeys bind --key ctrl+alt+1 --monitor U2725QE --input thunderbolt
& $bin hotkeys bind --key ctrl+alt+i --monitor U2725QE --cycle thunderbolt,hdmi1,dp1
& $bin hotkeys list --json
& $bin hotkeys check
& $bin hotkeys run
# 实际按键并观察日志，Ctrl-C 退出。用实际支持的输入名替换示例。
```

确认冲突报错、忙碌时不积压、拔插后重新识别序列号。F12 为 Windows 保留，
不能注册；建议用 `ctrl+alt`，Win 组合可能被系统占用。
仅在已准备 OSD / 另一台电脑回切方式后测试跨电脑切源。
切走可能使当前电脑 DDC 不可达，保留 USB 线不代表能回切。

自启动验收前用 `Get-ScheduledTask -TaskName 'dellctl-hotkeys-*'` 检查，
不要覆盖自己的正式运行配置。

```powershell
& $bin hotkeys install
Get-ScheduledTask -TaskName 'dellctl-hotkeys-*' |
    Format-List TaskName, State, Principal, Actions
Get-Content "$env:LOCALAPPDATA\dellctl\logs\hotkeys.log" -Tail 20
# 确认运行、实际触发，注销/登录后再次确认
& $bin hotkeys uninstall
$env:DELLCTL_CONFIG = $oldConfig
```

任务应在当前用户交互会话运行、无需保存密码、不提权；卸载后进程和任务消失，
绑定文件保留。任务名含用户摘要；引用安装时 `.exe` 和配置绝对路径，
移动程序需重新安装。

## 故障和进一步逆向

如果 `list --brief` 有型号而 `list` 报 `0xC0262582`（-1071241854），
说明 Windows 有屏幕身份信息，但发送 DDC/CI 请求失败。Windows 后端对 I²C
发送和接收错误最多重试两次，仅重试读取。文本列表合并完全相同的错误。

当亮度、对比度和输入源都出现 I²C 传输错误，且能力串也出现该错误或仅有缓存时，
`list` 和 `status` 尝试通过系统 NVIDIA 驱动的 NVAPI 查询对应显示器的
`NV_GPU_DISPLAYIDS.isDynamic`。确认属于 MST 后，文本提示不支持独立控制，
JSON 各字段返回 `{"state":"unsupported","reason":"mst"}`。可读取的屏幕仍显示
实时值。无法确认拓扑时保留原错误。写入失败仍非零退出。

对于 MST 串联，可将报错的屏幕单独直连显卡，
用 `status --monitor U2723QE --refresh --json` 对比两种接线下的结果。

依次检查 OSD、睡眠状态、视频线、扩展桌面、GPU 驱动和直连。
USB-only、部分拓展坞、DisplayLink、镜像拓扑不保证可用；警告或空列表不是成功验收。
HDR/预设/传感器可能阻止手动亮度写入，应保留回读不匹配错误。

如果 Windows DDPM 能控制而 Dxva2 不能，再针对 USB HID、GPU 厂商接口或私有服务
做动态跟踪；公共 VCP 足够时无需重新逆向整个应用。Windows 程序可以在 Mac 静态分析，
但驱动调用和硬件链路最终需 Windows 真机。

官方 API：
[GetVCPFeatureAndVCPFeatureReply](https://learn.microsoft.com/en-us/windows/win32/api/lowlevelmonitorconfigurationapi/nf-lowlevelmonitorconfigurationapi-getvcpfeatureandvcpfeaturereply)、
[SetVCPFeature](https://learn.microsoft.com/en-us/windows/win32/api/lowlevelmonitorconfigurationapi/nf-lowlevelmonitorconfigurationapi-setvcpfeature)、
[GetPhysicalMonitorsFromHMONITOR](https://learn.microsoft.com/en-us/windows/win32/api/physicalmonitorenumerationapi/nf-physicalmonitorenumerationapi-getphysicalmonitorsfromhmonitor)、
[RegisterHotKey](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey)。
