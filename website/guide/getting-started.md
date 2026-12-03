---
title: 快速上手
description: 了解 Otoha 音羽输入法的组件构成、系统要求与安装启用步骤。
---

# 快速上手

Otoha（音羽）是一款在本地 CPU 上运行整句神经模型的中文拼音输入法，支持 Linux（Fcitx5）、Windows 10/11 与 macOS 14+。

## 三个组件的分工

| 组件 | 职责 | 网络访问 |
| :--- | :--- | :---: |
| 输入法前端（Linux `fcitx5-otoha` / Windows 独立版 Rime + Weasel / macOS 原生 `InputMethodKit`） | 接收按键、绘制悬浮候选框与上屏文本 | 不联网 |
| 推理守护进程（`otoha-runtime`） | 运行 ONNX 神经网络、OLEX v1 经典词库、拼音切分、用户词与本地配置 | 不联网 |
| 控制面板（`otoha-studio`） | 系统托盘、输入方案与手感设置、`.omp` 模型管理、更新与公告 | 默认离线，经同意后按需联网 |

::: tip 关闭控制面板不影响打字
输入法前端通过本机 Unix Socket（Linux / macOS）或 Windows Named Pipe 直连 `otoha-runtime`。关闭 Otoha Studio 窗口甚至退出 Studio 都不会中断打字；守护进程意外退出时前端也会自动拉起。
:::

## 系统要求

- Windows：Windows 10 / 11（64 位 x86_64）。日常打字不需要管理员权限，仅安装、覆盖升级和卸载需要 UAC 确认。
- macOS：macOS 14（Sonoma）及以上，官方预编译包面向 Apple Silicon（M 系列芯片），Intel Mac 支持 [从源码构建](/spec/building-from-source)。原生集成系统 `中/英` 切换与 LaunchAgent 自启，与系统输入法及鼠须管共存。
- Linux：提供官方 OpenPGP 签名软件源，直接支持 **Arch Linux**、**Ubuntu 24.04 / 26.04**、**Debian 13** 与 **Fedora 43 / 44 / 45**（Fcitx5 5.1+，Wayland 与 X11 均支持）。其他发行版可 [从源码构建](/spec/building-from-source)。
- 硬件：任意 64 位 x86_64 或 Apple Silicon 处理器，无独立显卡要求。内存占用约 190–250 MiB，使用 30 MiB 轻量模型时更低。

## 安装与启用流程

1. 安装主程序：
   - Windows 用户在 [下载中心](/download) 获取 `Otoha-Setup-0.4.1-x64.exe`，详细步骤见 [Windows 安装与卸载](/guide/install-windows)。
   - macOS 用户可通过终端一键脚本或 GitHub Release `.pkg` 安装，详细步骤见 [macOS 安装与卸载](/guide/install-macos)。
   - Linux 用户通过官方签名软件源（`pacman` / `apt` / `dnf`）安装 `otoha`，详细步骤见 [Linux（Fcitx5）安装](/guide/install-linux)。
2. 加载第一个 `.omp` 模型：
   - 刚装完还没有模型时，`otoha-runtime` 会停留在无模型待机状态。
   - 打开 **Otoha Studio -> 模型管理**，在「官方模型库」里下载并启用推荐的 `otoha-20261202y`（或展开底部的「手动导入本地 .omp 模型文件」离线导入）。校验解包完成后立即生效，不需要重启输入法。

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
