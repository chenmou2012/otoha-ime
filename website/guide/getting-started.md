---
title: 快速上手
description: 了解 Otoha 音羽输入法的组件构成、系统要求与安装启用步骤。
---

# 快速上手

Otoha（音羽）是一款在本地 CPU 上运行整句神经模型的中文拼音输入法，支持 Linux（Fcitx5）、macOS（原生 InputMethodKit）与 Windows 10/11。

## 四个组件的分工

| 组件 | 职责 | 网络访问 |
| :--- | :--- | :---: |
| 输入法前端（Linux `fcitx5-otoha` / macOS 原生 `Otoha.app` / Windows 独立版 Rime + Weasel） | 接收按键、绘制悬浮候选框与上屏文本 | 不联网 |
| 推理守护进程（`otoha-runtime`） | 运行 ONNX 神经网络、OLEX v1 经典词库、拼音切分、用户词与主配置（`config.json`） | 不联网 |
| 统一控制面（`otohactl` / `otoha-ctl`） | 守护进程冷启拉起、系统定时器托管、模型导入下载、离线签名校验与诊断 | 默认离线，经同意后按需联网 |
| 图形控制面板（`otoha-studio`） | 按需启动的图形设置界面与可选托盘入口，所有控制操作均委托本机 `otohactl` | 不直接联网 |

::: tip 关闭控制面板释放内存且不影响打字
输入法前端通过本机 Unix Socket（Linux / macOS）或 Windows Named Pipe 直连 `otoha-runtime`。Otoha Studio 默认按需启动、关闭窗口即退出释放内存（如习惯托盘常驻，可在「手感与隐私」中按需开启）；后台定时更新由系统原生定时器调用 `otohactl update tick` 独立驱动，守护进程意外退出时前端也会经 `otohactl service ensure` 自动拉起。
:::

## 系统要求

- Windows：Windows 10 / 11（64 位 x86_64）。日常打字不需要管理员权限，仅安装、覆盖升级和卸载需要 UAC 确认。
- macOS：原生 `InputMethodKit` 输入法包（支持 Apple Silicon 与 Intel，通过统一安装脚本或源码构建安装至 `~/Library/Input Methods/Otoha.app`）。
- Linux：提供统一自托管安装脚本与官方 OpenPGP 签名软件源，直接支持 **Arch Linux**、**Ubuntu 24.04 / 26.04**、**Debian 13** 与 **Fedora 43 / 44 / 45**（Fcitx5 5.1+，Wayland 与 X11 均支持）。其他发行版可 [从源码构建](/spec/building-from-source)。
- 硬件：64 位处理器（x86_64 或 Apple Silicon arm64），无独立显卡要求。内存占用约 190–250 MiB，使用 30 MiB 轻量模型时更低。

## 安装与启用流程

1. 安装主程序：
   - Windows 用户在 [下载中心](/download) 获取自包含安装包 `Otoha-Setup-0.4.2-rc.1-x64.exe`（已内置基础模型与 ONNX Runtime），详细步骤见 [Windows 安装与卸载](/guide/install-windows)。
   - Linux / macOS 用户可运行统一安装脚本（已内置基础模型与 ONNX Runtime），Linux 也可通过官方签名软件源（`pacman` / `apt` / `dnf`）安装 `otoha`，详细步骤见 [Linux（Fcitx5）安装](/guide/install-linux)。
2. 确认或切换 `.omp` 模型：
   - 使用自包含安装包或统一安装脚本安装后，已内置基础模型包，可直接打字并自动追新；若通过不含模型的发行版软件包或源码首次安装，`otoha-runtime` 会停留在无模型待机状态。
   - 打开 **Otoha Studio -> 模型管理**，在「官方模型库」里下载并启用推荐的 `otoha-20261205h`（或展开底部的「手动导入本地 .omp 模型文件」离线导入）。校验解包完成后立即生效，不需要重启输入法。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-models.png" alt="Otoha Studio 模型管理界面：官方模型库与已安装模型列表" />
  <figcaption>Otoha Studio「模型管理」页：直接在线下载或手动导入单个 .omp 模型包并热切换</figcaption>
</figure>

3. 切换输入法并按习惯微调：
   - 切换到 Otoha 后即可直接输入整句。需要切换双拼、配置模糊音或修改候选页大小与 `Tab` 轮换键时，打开 **输入方案** 或 **手感与隐私**，详见 [Studio 与输入体验](/guide/studio-and-models)。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/fcitx5-typing-light.png" alt="Linux Fcitx5 下使用 Otoha 输入整句的实际候选框截图" />
  <figcaption>Linux Fcitx5（otoha-light 主题）实际打字效果：顶部展开全拼音节，第 1 候选末尾在低分差停手后显示 ⇥</figcaption>
</figure>
