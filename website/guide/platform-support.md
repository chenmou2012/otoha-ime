---
title: 平台支持分级与维护者招募
description: Otoha 音羽输入法显式平台支持分级（Linux Tier 1、Windows Tier 2、macOS Tier 3）、发版保障策略，以及 Windows 与 macOS 平台维护者认领指南。
---

# 平台支持分级与维护者招募

Otoha 的开发资源聚焦于把核心输入法引擎与主力桌面体验打磨到极致。为了避免给用户留下“全平台同等可用”的误导预期，我们采用显式三级平台支持制度，并在架构层面将推理引擎与会话状态机抽离为跨平台共享核心，方便社区开发者低门槛接手非主力平台。

<PlatformSupportGrid />

## 三级支持定义与发版策略

| 维度 | Linux（Tier 1 · 主力） | Windows 10 / 11（Tier 2 · 次级） | macOS（Tier 3 · 实验占位） |
| :--- | :--- | :--- | :--- |
| **可用性承诺** | 尽最大努力保证全部核心功能稳定可用 | 不保证开箱即用，通常经少量修复可正常使用 | 仅保留实验源码，不保证能编译或运行 |
| **专属特性投入** | 优先落地平台专属特性与桌面深度集成 | 以保持基础链路可用和修复阻断问题为主 | 暂未投入日常开发 |
| **发版前验证** | 实机全量回归（Wayland / X11 / 不可变发行版） | 保障 CI 编译产出，实机多环境覆盖有限 | 不列入发版检查，不提供预编译安装包 |
| **缺陷阻断发版** | 核心功能回退阻断发版 | 仅严重构建失败阻断；部分兼容问题延迟修复 | 不阻断 |
| **维护状态** | 核心作者主力维护 | **招募平台维护者** | **急需平台维护者** |

## 为什么 Linux 是 Tier 1 主力平台

Linux 桌面生态长期缺少兼顾**本地隐私、上下文整句精度与毫秒级手感**的现代中文输入法。Otoha 将 Linux（Fcitx5 5.1+）作为首要发力方向，持续投入以下平台专属能力：

- **Wayland 与 X11 原生极光悬浮面板**：独立 `otoha-dark` / `otoha-light` 主题，内置神经底线与低分差 `⇥` 轻提示。
- **环绕文本（Surrounding Text）直连**：直接从支持的桌面应用获取光标前文，驱动 V2 上下文编码器完成实时语境消歧。
- **零发行版打包依赖的一键部署**：通过 `install.sh` 覆盖 Arch、Ubuntu、Debian、Fedora、openSUSE 及不可变系统（Fedora Silverblue、Bazzite、SteamOS、NixOS `--no-sudo`），并由 `systemd --user` 托管守护进程与定时更新。
- **原子槽位升级与自动回滚**：主程序升级失败自动切回上一健康版本，避免输入法不可用。

## 为什么接手 Windows / macOS 的门槛远低于从零写输入法

Otoha V2 已经把输入法最复杂、最容易分叉的逻辑完全沉淀在平台无关的 Rust 核心里（完整拓扑见 [系统架构](/spec/architecture)）：

1. **`otoha-runtime`（纯 Rust Native SIMD 推理守护进程）**：已原生支持 x86_64（AVX-512 / AVX2）与 ARM64（NEON），负责拼音切分、上下文神经网络推理、OMP v2 / OLP v1 / ORP v1 加载与本地习惯库管理。
2. **`otoha-session`（纯标准库 C99 ABI 会话状态机）**：零三方依赖，统一处理按键状态机、Tab 原地整句轮换、环绕文本窗口、标点顶屏、中英混输与离线工具箱，通过稳定 C99 头文件暴露给 C++ / Swift 前端调用。

因此，Tier 2 / Tier 3 维护者**不需要懂神经网络或重写拼音切分器**，只需专注对应操作系统的薄壳前端、输入法框架桥接与打包分发。

---

## Windows（Tier 2）维护者上手清单 {#windows-tier-2}

对应目录：[`frontends/windows-weasel/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/frontends/windows-weasel) 与 [`packaging/windows/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/packaging/windows)。

**当前重点协作方向**：

- **多环境实机验证与排障**：覆盖 Windows 10 / 11 不同版本、多屏高 DPI 缩放、常见 Electron / 浏览器 / 终端应用中的候选窗跟随与焦点切换。
- **TSF 环绕文本与 V2 上下文接入**：将 Windows TSF 的上下文读取能力接入 `otoha-session`，释放 V2 前文消歧能力。
- **Weasel 独立命名空间守护**：严格维持 5 组独立 COM GUID、`Software\Otoha\Weasel` 注册表根键与 `%APPDATA%\OtohaRime`，确保永不污染官方小狼毫。
- **打包脚本规范**：修改 `packaging/windows/{otoha-setup.iss,build-installer.ps1,build-weasel-otoha.ps1,uninstall.ps1}` 时保留 UTF-8 BOM（`\xEF\xBB\xBF`）。

> 愿意协助维护 Windows？在上方卡片直接点击 **「认领 Windows 维护」** 提交预填 Issue，或在 GitHub Discussions 留言即可对接。

---

## macOS（Tier 3）维护者上手清单 {#macos-tier-3}

对应目录：[`frontends/macos/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/frontends/macos)。

**当前现状**：仓库仅包含早期 Swift / InputMethodKit 实验性骨架，尚未经过真机完整编译与日常打字验证。

**从 Tier 3 推进至可用的关键里程碑**：

1. **跑通真机编译与 C99 FFI 链接**：将 `otoha-session` 静态库 / XCFramework 接入 Swift InputMethodKit 工程，确认在 Apple Silicon（ARM64 NEON）与 Intel Mac 上可正常启动并连接本机 `otoha-runtime`（Unix Domain Socket）。
2. **原生候选窗与快捷键交互**：实现极光深浅悬浮窗、低分差 `⇥` 提示与 `Tab` 原地整句轮换，并对接 `IMKTextInput` 光标前文读取。
3. **后台托管与分发打包**：完善 `launchd` 用户级守护进程托管、`.app` / `.dmg` 构建流程，以及面向社区分发的签名与公证脚本。

> 熟悉 Swift / InputMethodKit 且希望把 Otoha 带到 macOS？点击上方 **「认领 macOS 维护」** 开启认领 Issue，我们会全力配合核心侧 C99 ABI 与 `otoha-runtime` 联调支持。
