---
title: 平台支持策略与社区认领
description: Otoha 音羽输入法平台维护边界说明：Linux（Fcitx5）为唯一官方维护与发版平台；Windows 与 macOS 保留历史源码骨架供社区认领。
---

# 平台支持策略与社区认领

自 **`v0.5.0-rc.1`** 起，Otoha 的官方开发、CI、发版与实机验证精力全面聚焦于 **Linux（Fcitx5）** 单一主力平台，以零历史包袱的方式持续打磨纯 Rust SIMD 推理引擎、上下文整句体验与 AI Agent / SAE 定制生态。

为了不给非 Linux 用户制造「全平台同等可用」的误导预期，仓库中的 Windows 与 macOS 前端及打包骨架明确标为 **Unmaintained（停止官方维护，欢迎社区认领）**，并已移出官方 CI 与 Release 流水线。

<PlatformSupportGrid />

## 维护边界与发版策略

| 维度 | Linux（Fcitx5 · 唯一官方维护） | Windows 10 / 11（Unmaintained） | macOS（Unmaintained） |
| :--- | :--- | :--- | :--- |
| **维护状态** | 核心作者主力维护 | **停止官方维护（欢迎社区认领）** | **停止官方维护（欢迎社区认领）** |
| **CI 与发版流水线** | 完整 CI（Rust / Studio / Fcitx5 / 零网络审计）+ 自动产出轻量便携包 | 已移出官方 CI 与 `release.yml` | 已移出官方 CI 与 `release.yml` |
| **预编译安装包** | 提供精简 `otoha-<ver>-linux-x86_64.tar.gz` 与 `install.sh`（零 ORT 依赖） | 不再随新版发布（历史 `v0.4.2-rc.1` 归档仅留存 GitHub Releases） | 不提供预编译包 |
| **发版前验证** | 实机全量回归（Wayland / X11 / 不可变发行版） | 不纳入发版验证 | 不纳入发版验证 |

## 为什么聚焦 Linux（Fcitx5）

Linux 桌面生态长期缺少兼顾**本地隐私、上下文整句精度与毫秒级手感**的现代中文输入法。聚焦 Linux（Fcitx5 5.1+）后，我们可以把全部工程精力投入到真正决定日常打字体验的能力上：

- **Fluent 2 流畅动效候选框与经典主题双轨并存**：新增独立纯 Rust 光栅化 UI 插件 `fcitx5-otoha-ui`（与 Otoha Studio 同源的中性石墨 / 云白 Mica 材质、焦点胶囊滑动与 Tab 差异字微动效），同时完整保留 `otoha-dark` / `otoha-light` 静态主题供 `classicui` 使用。

::: info 流畅动效候选框的桌面环境支持边界
完整的候选框复杂动效（呼出上浮、焦点胶囊平滑滑动、窗口尺寸形变与 Tab 差异字微动效）目前在 **KDE Plasma Wayland** 与 **X11 / XWayland** 环境下提供完整原生支持，安装后默认自动启用，并可在 **Otoha Studio → 手感与隐私** 中随时一键切回经典 UI。

在 **GNOME Wayland**、**Hyprland / Sway / Niri** 等其他 Wayland 合成器环境下，由于合成器输入法弹窗协议差异，插件将自动回退至 Fcitx5 经典无动效 UI（`classicui` / `kimpanel`），**完全不影响正常打字与上下文整句推理**。
:::
- **环绕文本（Surrounding Text）直连**：直接从支持的桌面应用获取光标前文，驱动 V2 上下文编码器完成实时语境消歧。
- **单守护进程与零外部推理库依赖**：彻底移除 ONNX Runtime（`libonnxruntime.so`）与 `otoha-update.timer`，单守护进程 `otoha-runtime` 统一托管纯 Rust SIMD 推理与可选后台轮询。
- **零发行版打包依赖的一键部署**：通过 `install.sh` 覆盖 Arch、Ubuntu、Debian、Fedora、openSUSE 及不可变系统（Fedora Silverblue、Bazzite、SteamOS、NixOS `--no-sudo`），并具备原子槽位热升级与 5 秒健康自动回滚。

## 为什么社区接手 Windows / macOS 的门槛依然很低

尽管官方停止维护非 Linux 前端，Otoha 的核心能力仍严格抽离为跨平台解耦的 Rust 库（完整拓扑见 [系统架构](/spec/architecture)）：

1. **`otoha-rt`（纯 Rust Native SIMD 推理核心库）**：零网络、零异步、零 IPC、零平台条件编译，原生支持 x86_64（AVX-512 VNNI / AVX2）与 ARM64（NEON `dotprod`），直接承载 OMP v2.0、SAE 稀疏 `JumpReLU` 补丁、OLP v1.0 与 ORP v1.0。
2. **`otoha-session`（纯 `std` C99 ABI 会话状态机）**：零外部 crate 依赖，统一处理按键状态机、Tab 原地整句轮换、环绕文本窗口、标点顶屏与中英混输，通过稳定 C99 头文件暴露给 C++ / Swift 前端调用。

因此，希望将 Otoha 带回 Windows 或 macOS 的社区维护者**不需要懂神经网络或重写拼音切分器**，只需基于既有源码骨架适配操作系统薄壳前端、IPC 传输与打包流程。

---

## Windows 社区认领指引 {#windows-tier-2}

保留源码目录：[`frontends/windows-weasel/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/frontends/windows-weasel) 与 [`packaging/windows/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/packaging/windows)（已标注 `Unmaintained`）。

- 已有基础：5 组独立 COM GUID、独立注册表根键 `Software\Otoha\Weasel`、独立用户目录 `%APPDATA%\OtohaRime` 以及 Inno Setup 6 打包脚本骨架（修改 `.ps1` / `.iss` 时请保留 UTF-8 BOM `\xEF\xBB\xBF`）。
- 认领后待适配项：对接 `v0.5.0+` 单守护进程 `otoha-runtime` 控制协议与纯 Rust OMP v2.0 运行时（移除旧 `onnxruntime.dll` 打包步骤），并建立独立 Windows 实机回归与分发链路。

> 愿意认领 Windows 平台维护？在上方卡片点击 **「认领 Windows 维护」** 提交预填 Issue 即可对接。

---

## macOS 社区认领指引 {#macos-tier-3}

保留源码目录：[`frontends/macos/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/frontends/macos)（已标注 `Unmaintained`）。

- 已有基础：早期 Swift / InputMethodKit 实验性前端骨架及 C99 ABI 桥接草图。
- 认领后待推进项：真机编译链接 `otoha-session` 与 `otoha-runtime`（ARM64 NEON）、完善原生候选窗与 `IMKTextInput` 光标前文读取，以及 `launchd` 托管与 `.app` / `.dmg` 签名公证打包。

> 熟悉 Swift / InputMethodKit 且希望把 Otoha 带到 macOS？点击上方 **「认领 macOS 维护」** 开启认领 Issue，我们会在核心库 C99 ABI 与协议侧提供配合。
