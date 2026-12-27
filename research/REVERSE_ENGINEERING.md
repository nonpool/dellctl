# DDPM 协议还原记录

本文记录最初 Swift/C 实现时的逆向证据与硬件样本，不代表当前设置值。
0.3.0 已迁移到 Rust，协议对应 `src/protocol.rs`、`src/monitor.rs` 和
`src/platform/macos.rs`；Windows 后端见 `src/platform/windows.rs`。
当前验证见 [Rust 验证记录](RUST_VALIDATION.md)，旧实现保留用于历史对照。

## 范围和方法

目标是用户本机的 `/Applications/DDPM/DDPM.app`，只还原显示器枚举、亮度、
对比度、自动亮度及主输入源控制。遵循 [morluto/rea](https://github.com/morluto/rea)
的流程：目标归类 → 保留静态证据 → 定位方法/调用参数 → 独立实现 → 硬件验证。
未反编译整个应用；没有原始源码恢复或完整等价重建的主张。

REA 7.2.0 从官方 npm registry 获取，使用已有 Node 运行公共 `scripts/rea.mjs`
入口。本机没有 Hopper/Ghidra/IDA，未安装这些引擎、未更改 Codex MCP 配置。
实际使用 REA 的无引擎检查；函数体分析使用系统 `otool` / `llvm-objdump`，
下表不会把普通 LLVM 输出冒称为 REA 反编译结果。

## 目标身份

- DDPM 版本：`2.3.0.2005`
- 主程序 SHA-256：`492a30d167db59e45af5dc659bfc7a9c04c048a666937f7a9d2faa7009f2607b`
- 分析架构：arm64，Universal 文件中切片偏移 `8355840`
- Mach-O UUID：`05F8CC6E-16F9-39B1-A09B-33CD781C5F52`
- 下表地址均为静态 VM 地址，不是 ASLR 后的运行时地址。

## REA 证据

本地生成的大型证据在 `research/evidence/`，被 `.gitignore` 排除；
不分发 Dell 二进制或大段反汇编。

| 操作 | 原始 Evidence ID | 文件 |
| --- | --- | --- |
| `inspect-desktop-application /Applications/DDPM` | `ev_bf30d7896d40d0474c587c328009df1da8c471843045c3bac6ec306a096d5d1a` | `evidence/rea-desktop.json` |
| `inspect-macho /Applications/DDPM/DDPM.app` | `ev_ca9a331f3d87c978e05204051023bbab4900da14e1644f82dd71c476abb41848` | `evidence/rea-macho.json` |

第一项观察了 185 个目录条目、9 个文件头（672 bytes），只能证明其扫描范围内
的原生应用候选，不是每个文件的内容摘要。第二项识别 arm64、导入表、系统框架
和 33 个依赖项；导入/导出并非穷尽。REA 静态检查不证明代码曾执行。

可重复执行（`rea` 或官方 `npx -y rea-agents@7.2.0`）：

```sh
rea inspect-desktop-application /Applications/DDPM --detail summary \
  --evidence_output /absolute/new/desktop.json --json
rea inspect-macho /Applications/DDPM/DDPM.app --detail summary \
  --evidence_output /absolute/new/macho.json --json
bash scripts/collect-evidence.sh
node scripts/objc-methods.mjs research/evidence/objc.txt > research/evidence/methods.json
```

`objc-methods.mjs` 解析的是 `otool` 的相对 Objective-C 方法表并连接 selector
表，selector 起始地址固定于上述 DDPM build，不是通用 Mach-O 解析器。

## 静态观察

| 方法 / 位置 | 观察 | 独立实现 |
| --- | --- | --- |
| `M1DDCCI readDDCCIWithAVService:VCPCmd:ReadMode:isForceRunDDCCI:result:` `0x100212c84` | `[82 01 VCP checksum]`；发送两次，每次间隔 60ms，然后读 12 bytes | `Monitor.query/read` |
| `M1DDCCI writeDDCCIWithAVService:VCPCmd:value:isForceRunDDCCI:` `0x10021343c` | `[84 03 VCP high low checksum]`，`IOAVServiceWriteI2C(service, 0x37, 0x51, ...)` | `Monitor.write` |
| 上述方法 `0x100213558` | checksum 从 `0x3F` 起逐字节 XOR | `DDCPacket.request` |
| `M1DDCCI readDDCCICapabilityStringWithAVService:Offset:Reply:Length:` `0x100213a94` | `83 F3 offsetHi offsetLo checksum`，分块能力查询 | `Monitor.capabilitiesText` |
| `StringUtil updateAutoBrightness:setvalue:error:` `0x100276550` | 先读 VCP `0x66`；on=`(old & 0xFFFC) \| 2`；off=`(old & 0xFFFC) \| 1`；写回 `0x66` | `setAutoBrightness` |
| `StringUtil fetchAutoBrightness:error:` `0x100276a7c` | 先检查支持；`value & 2` 为 On，否则 `value & 1` 为 Off，其余为未知 | `DDCPacket.autoBrightness` |
| `StringUtil isSupportALSWithDisplay:` `0x10027ed70` | 支持标记：`66(0F02/0D02/0102/00F2/00D2)`；另有 U5226KW 型号特例 | `Capabilities.supportsAutoBrightness` |
| `StringUtil fetchActiveInputSource:error:` `0x10027151c`，`0x1002715a8` | 读取 VCP `0x60`，与 `0xFF` 后查输入名 | 输入源状态、循环切换 |

亮度 `0x10`、对比度 `0x12` 是 MCCS VCP，DDPM 配置中的 `VCPs`、应用方法、
标准协议和实机读写相互印证。独立实现添加长度、opcode、VCP code、offset、
checksum 校验，以及有界重试；并非逐行复制 DDPM。

`libDellMonitorSdkLib.dylib` 中确实有 `GetBrightness/SetBrightness` 等导出，
但最终程序不链接、不复制、不调用该库。`otool -L` 验证生成的 CLI 只依赖
系统框架和 Swift 运行库。

## 实机证据

机器为 Apple M5 Pro，发现两个 `Location=External` 的 `DCPAVServiceProxy`。
直接通过 `IOAVServiceCopyEDID` 读取 EDID，验证 base-block checksum 和厂商 DEL，
再用 model + 文本 serial 选择目标，不依赖 DDPM 缓存配置。

| 目标 | 读取 | 写入验证 |
| --- | --- | --- |
| U2723QE | brightness 53/100、contrast 54/100、input raw `0x1111` = HDMI1；VCP 66 明确 unsupported，能力串也没有 66 | brightness 54→53、contrast 55→54，回读确认 |
| U2725QE | brightness 3/100（动态）、contrast 97/100、input raw `0x1919` = Thunderbolt；`66(00F2)`，raw `0x42` = on | auto brightness `0x42→0x41→0x42`、contrast 98→97，回读确认 |

可见 U2725QE 的 bit 6 在切换自动亮度前后保持不变。这里不猜测 bit 6 的含义。
DDPM 当时仍在运行，所以这是“独立程序直接通信成功”的证据，不是“所有应用
并发控制总能正常工作”的证据。二进制链接关系与实现不依赖 DDPM 进程。

快捷键使用新实现的 Carbon 注册和 AppKit 事件循环，不复用 DDPM 全局快捷键
配置。已通过实际注册并注销检查；配置存于 `evidence/test-hotkeys.json`，不是
用户默认配置。LaunchAgent 安装后 `launchctl print` 显示 `state=running`，
日志为 `Listening for 1 hotkeys`；随后成功卸载，进程已退出。真实按键触发与
切换到其他电脑没有进行，避免中断显示。另发送了 U2723QE 当前已激活的
HDMI1 命令；这是同输入写入测试，不证明跨电脑切换后的 DDC 可达性。

## Rust macOS 下游显示器写入修复

连接改为 Mac USB-C → U2725QE → U2723QE 后，IORegistry 仍为两台显示器
分别提供外部 `DCPAVServiceProxy`。枚举、EDID 和 VCP 读取正常，但原 Rust
实现设置 U2723QE 亮度 100→99 后，持续数秒回读仍为 100；不是单纯写后等待不足。

继续分析上述同一 DDPM build，定位到此前遗漏的写前序列：

| 方法 / 位置 | 观察 |
| --- | --- |
| `StringUtil updateBrightnessLevel:setvalue:` `0x100270448` | 亮度仍通过普通 VCP `0x10` 设置 |
| `DDCCtl Set::::::` `0x10015240c`，调用段 `0x100152560–0x100152604` | IOAV 路径先调用 clean，普通 VCP 再等待 60ms，最后调用 write |
| `M1DDCCI cleanDDCCIWithAVService:isForceRunDDCCI:` `0x100214270` | 三次 Get VCP `0x00`，每次发送前等待 60ms；包为 `82 01 00 BC`；不读取回复；发送失败立即返回 |

`src/platform/macos.rs` 的所有 Set VCP 现在先执行此序列，保留原有写后等待
和上层回读校验。这里发送的是查询 `0x00`，不是设置该 VCP。只增加写入前
约 180ms 的等待，不改变 list、能力缓存、只读查询或 Windows 后端。
DDPM 对 E0/E1/D6 另有 150ms 等待；当前 CLI 不提供这些写入操作。

实机补齐该序列后，U2723QE 的 100→99 首次回读即成功，后续多次读取稳定为
99，最后写回并确认 100。这证明当前双 IOAV 通路的拓扑可控，不证明任意 MST
或 USB-only 通路均可控。实现未引入 Dell SDK，也未关闭或修改 DDPM。

## 能力边界

1. 枚举与状态：本机两台已验证；失败/不支持/未知独立表达。
2. 亮度、对比度、自动亮度控制：已实机写入、回读、恢复；自动亮度保留其他位。
3. 设置快捷键：配置、固定输入、循环输入、冲突检查、前台监听和 LaunchAgent
   管理均已实现；实际跨电脑切换与回切能力仍未验证。

USB HID、Intel I2C、DisplayLink、PBP/PIP、USB KVM 关联、固件升级不在实现范围。
无硬件模拟器全覆盖；自动测试覆盖数据包、能力串、EDID、输入循环和快捷键解析，
不声称覆盖所有 macOS 权限、线缆、睡眠状态或显示器型号。
