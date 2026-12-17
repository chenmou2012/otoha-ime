---
title: 快速上手
description: 几分钟内完成 Otoha 音羽输入法的安装、启用与基础模型检查，并了解组件分工与平台支持等级。
---

# 快速上手

Otoha（音羽）是一款本地运行的上下文感知中文神经整句输入法，由纯 Rust SIMD 推理引擎驱动，不需要独立显卡、ONNX Runtime 或云端联想。

**平台支持状态**：Linux（Fcitx5）是 **Tier 1 主力维护平台**，Windows 10/11 是 **Tier 2 次级支持**，macOS 是 **Tier 3 实验占位**（Windows 与 macOS 正在招募维护者，详见 [平台支持分级与维护者招募](/guide/platform-support)）。

## 1. 确认系统要求

- **Linux（Tier 1）**：任意 64 位 `x86_64` 发行版，已安装 Fcitx5 5.1+（Wayland 与 X11 均支持）。便携脚本覆盖 Ubuntu 24.04+、Debian 13+、Fedora 40+、Arch Linux / Manjaro、openSUSE，并支持不可变系统（Silverblue / Bazzite / SteamOS / NixOS）的无 root 安装。
- **Windows（Tier 2）**：Windows 10 / 11（64 位 `x86_64`），使用独立 COM 标识与注册表路径，可与官方小狼毫同时安装。
- **硬件**：任意 64 位桌面 CPU，无需独显。端侧 W4 模型包约 30 MiB，常驻内存约 64–71 MiB。

## 2. 安装并启用输入法

::: code-group

```bash [Linux (Tier 1 · 标准)]
curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh
```

```bash [Linux (不可变系统 / 无 root)]
curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh -s -- --no-sudo
```

```bash [Linux (纯离线安装)]
curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh -s -- --offline
```

:::

Windows 用户请前往 [下载中心](/download#windows) 获取最新 64 位安装包，完整步骤与卸载说明见 [Windows（Tier 2）安装与卸载](/guide/install-windows)。

安装完成后按两步启用：

1. **在系统输入法列表里添加 Otoha**：
   - Linux：打开 `fcitx5-configtool`，搜索并添加 **Otoha（音羽）**。如未立即出现，X11 下执行 `fcitx5 -r -d`，KDE Wayland 下在系统设置「虚拟键盘」重新选中 Fcitx5 或注销重登。详细步骤见 [Linux（Fcitx5 · Tier 1）安装](/guide/install-linux)。
   - Windows：安装完成后按 `Win + Space` 切换到 **Otoha 音羽输入法**。
2. **用终端确认运行状态（可选）**：

```bash
otohactl status
otohactl doctor
```

两项命令正常返回即说明 `otoha-runtime` 守护进程、活跃 `.omp` 模型与系统服务均已就绪。

## 3. 打开 Studio 调整手感与模型

在应用菜单或终端运行 `otoha-studio` 打开控制面板，可以随时：

- 切换全拼、7 套内置双拼（含小鹤、自然码、微软等）或自定义双拼键位；
- 在线下载或离线导入 `.omp` 模型包、`.olp` 扩展词库与 `.orp` 规则包，校验后即时热切换；
- 调整候选数、横竖排、标点顶屏、`Tab` 整句轮换与无痕隐私模式（ZDR）。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-models.png" alt="Otoha Studio 推理引擎界面：官方模型库与已安装模型列表" />
  <figcaption>Otoha Studio「推理引擎」页：支持在线拉取或离线导入 .omp 模型、SAE 补丁与扩展包</figcaption>
</figure>

::: tip 关闭 Studio 窗口不影响打字
输入法前端通过本机 Unix Socket（Linux）或命名管道（Windows）直接连接后台的 `otoha-runtime`。Otoha Studio 默认关闭窗口即退出以释放 WebView 内存；如果守护进程意外退出，前端会经 `otohactl service ensure` 自动拉起。
:::

## 4. 组件分工一览

| 组件 | 职责 | 联网行为 |
| :--- | :--- | :---: |
| 原生前端（`fcitx5-otoha` / Weasel TSF） | 接收按键、读取光标左侧前文、绘制候选窗与上屏 | 不联网 |
| 共享会话库（`otoha-session`） | 纯 `std` 会话状态机、双源前文仲裁与过期清零 | 不联网 |
| 推理守护进程（`otoha-runtime`） | 纯 Rust SIMD 运行 `.omp` / `.olp` / `.orp` 与私有习惯库 | 不联网 |
| 统一控制面（`otohactl`） | 服务托管、包管理、签名目录校验与可选更新 | 默认离线，经授权后按需联网 |
| 图形面板（`Otoha Studio`） | 本地可视化配置与统计，全部操作委托本机 `otohactl` | 不直接联网 |

## 下一步

- 了解 `Tab` 整句轮换、离线工具箱与方案配置：[Studio 与日常输入体验](/guide/studio-and-models)
- 理解引擎如何离线完成上下文消歧：[核心概念与工作原理](/guide/how-it-works)
- 排查安装与使用中的常见问题：[常见问题与排障](/guide/faq)
