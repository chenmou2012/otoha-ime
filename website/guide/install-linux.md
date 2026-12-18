---
title: Linux（Fcitx5 · Tier 1）安装
description: 在主流 Linux 发行版与不可变系统上安装、启用、更新和卸载 Otoha 音羽输入法（Fcitx5 原生插件）。
---

# Linux（Fcitx5 · Tier 1）安装

Linux 是 Otoha 的 **Tier 1 主力支持平台**（见 [平台支持分级](/guide/platform-support)）。原生 Fcitx5 5.1+ 插件 `fcitx5-otoha` 通过当前用户私有 Unix Domain Socket 直连纯 Rust 守护进程 `otoha-runtime`，不依赖 `librime`，可与 `fcitx5-rime`、`fcitx5-chinese-addons` 同时启用。

官方提供零包管理器依赖的便携安装脚本，覆盖 Ubuntu 24.04+、Debian 13+、Fedora 40+、Arch Linux / Manjaro、openSUSE Tumbleweed 等 `x86_64` 发行版，并支持 Silverblue、Bazzite、SteamOS、NixOS 等不可变系统无 root 部署。

## 1. 安装 Fcitx5 前置依赖

如果系统尚未安装 Fcitx5，先按发行版安装框架与配置工具：

::: code-group

```bash [Ubuntu / Debian]
sudo apt update && sudo apt install -y fcitx5 fcitx5-config-qt
```

```bash [Arch Linux / Manjaro]
sudo pacman -S --needed fcitx5 fcitx5-configtool
```

```bash [Fedora]
sudo dnf install -y fcitx5 fcitx5-configtool
```

```bash [openSUSE]
sudo zypper install -y fcitx5 fcitx5-configtool
```

:::

## 2. 运行安装脚本

安装包自带基础 `.omp` 模型，装完即可离线打字。按你的系统形态选择对应命令：

::: code-group

```bash [标准安装（推荐）]
curl -fsSL https://dl.otoha.madoromi.dev/install.sh | sh
```

```bash [无 root / 不可变发行版]
curl -fsSL https://dl.otoha.madoromi.dev/install.sh | sh -s -- --no-sudo
```

```bash [纯离线（不追新）]
curl -fsSL https://dl.otoha.madoromi.dev/install.sh | sh -s -- --offline
```

```bash [空气隔离目录安装]
sh install.sh --offline --offline-dir /path/to/offline-bundle
```

:::

脚本会按顺序完成五件事：

1. 下载对应版本便携归档 `otoha-<ver>-linux-x86_64.tar.gz` 并核验 `SHA256SUMS.txt`。
2. 解压到版本化目录 `~/.otoha/releases/<ver>/`，原子更新 `~/.otoha/current` 及 `~/.local/bin/{otoha-runtime,otohactl,otoha-studio}` 软链。
3. 将 Fcitx5 元数据与深浅主题写入 `~/.local/share/fcitx5/`。标准模式下仅对 `libotoha.so` 执行一次 `sudo install` 以便热重载；`--no-sudo` 模式将插件留在 `~/.otoha/fcitx5/` 并写入 `~/.config/environment.d/60-otoha-fcitx5.conf`（注销重登一次生效）。
4. 校验并预解包内置基础 `.omp` 模型至 `~/.otoha/models/`。
5. 注册并启动用户级 `systemd` 单守护进程（`otoha-worker.service`），并自动清理旧版本残留的 `otoha-update.timer`；非离线模式下在后台触发一次更新检查，若有更新的签名模型则自动拉取至 `~/.local/share/otoha/models/` 并热切换。

## 3. 在 Fcitx5 中启用并验证

1. 打开 **Fcitx5 配置**（`fcitx5-configtool`），搜索并添加 **Otoha（音羽）**。
2. 如果列表中尚未显示插件：X11 下运行 `fcitx5 -r -d`；KDE Wayland 下在系统设置「虚拟键盘」中重新选中 Fcitx5 或注销重登。
3. 运行体检命令确认守护进程、模型与系统服务全部正常：

```bash
otohactl status
otohactl doctor
```

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/fcitx5-typing-light.png" alt="Arch Linux KDE Wayland 下 Fcitx5 otoha-light 候选窗实拍" />
  <figcaption>Arch Linux KDE Wayland 下原生 Fcitx5（otoha-light 主题）打字候选框</figcaption>
</figure>

::: info 关于流畅动效候选框（`fcitx5-otoha-ui`）的桌面支持说明
安装包同时附带自研的 Fluent 2 流畅动效候选框插件 `libotohaui.so`：
- **KDE Plasma Wayland** 与 **X11 / XWayland**：默认自动启用，提供完整的呼出上浮、焦点胶囊平滑滑动、分数缩放与 Tab 差异字微动效，并自动跟随 Otoha Studio 深浅主题（可在 **Otoha Studio → 手感与隐私** 一键切回经典 UI 或开启减弱动态效果）。
- **其他 Wayland 合成器（如 GNOME Wayland、Hyprland / Sway 等）**：自动回退至 Fcitx5 经典无动效 UI（`classicui` / `kimpanel`），不影响正常打字。
:::

## 4. 升级与卸载

### 升级程序与模型

- **模型热更新**：由守护进程内置的 `otoha-updater` 后台每 6 小时自动检测，或在 **Otoha Studio → 推理引擎** / 终端运行 `otohactl model install` 拉取。新模型经过 OpenPGP 与 SHA-256 双重校验后存入 `~/.local/share/otoha/models/`，内置基础模型始终保留作为离线回退。
- **主程序原子升级**：在 **Otoha Studio → 更新与公告** 点击升级，或终端运行：

```bash
otohactl update download-app <版本号> && otohactl update apply
```

若新版 `libotoha.so` 与本机一致或采用 `--no-sudo` 安装，全程免密码静默原子切换；仅在系统插件目录中的 `libotoha.so` 发生变更时才通过 Polkit（`pkexec`）或 `sudo` 授权更新单个插件文件。重启后若健康检查失败，自动回滚到上一版本槽位。

也可以随时重新执行 `install.sh` 覆盖升级（检测到已有模型时自动跳过重复下载）。

### 卸载

```bash
curl -fsSL https://dl.otoha.madoromi.dev/install.sh | sh -s -- --uninstall
```

卸载会停用并清理 `systemd --user` 服务、`~/.otoha/`、`~/.local/bin/` 软链与 Fcitx5 插件文件。个人配置与用户模型保留在 `~/.config/otoha` 和 `~/.local/share/otoha`，需要彻底清空时请手动删除。
