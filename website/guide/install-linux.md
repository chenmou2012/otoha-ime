---
title: Linux（Fcitx5）安装
description: 通过类 rustup 统一安装脚本在主流 Linux 发行版上部署 Otoha、内置基础模型与 ONNX Runtime、启用后台自动更新并接入 Fcitx5。
---

# Linux（Fcitx5）安装

Linux 端提供原生 Fcitx5 5.1+ 插件 `fcitx5-otoha`，通过当前用户私有 Unix Domain Socket 连接 `otoha-runtime`，不依赖 `librime` 补丁，可与 `fcitx5-rime`、`fcitx5-chinese-addons` 同时启用。

Otoha 不再维护 AUR / APT / RPM 发行版软件源，统一通过**零包管理器依赖的自托管安装脚本**直接拉取官方预编译便携包、内置 ONNX Runtime 1.24.4 与默认基础模型包，覆盖 Ubuntu 24.04+、Debian 13+、Fedora 40+、Arch Linux / Manjaro、openSUSE Tumbleweed 等主流 `x86_64` 发行版。

## 1. 前置要求

确保系统已安装 Fcitx5 输入法框架（如尚未安装，脚本也会自动识别发行版并提示对应命令）：

- **Ubuntu / Debian**：`sudo apt update && sudo apt install -y fcitx5 fcitx5-config-qt`
- **Arch Linux / Manjaro**：`sudo pacman -S --needed fcitx5 fcitx5-configtool`
- **Fedora**：`sudo dnf install -y fcitx5 fcitx5-configtool`
- **openSUSE**：`sudo zypper install -y fcitx5 fcitx5-configtool`

## 2. 安装（自带基础模型，装完即用）

在终端执行：

```bash
curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh
```

脚本会自动完成以下步骤：
1. 下载对应版本便携归档 `otoha-<ver>-linux-x86_64.tar.gz` 并核验 `SHA256SUMS.txt`；
2. 部署到版本化用户目录 `~/.otoha/releases/<ver>/`，原子建立 `~/.otoha/current` 与 `~/.local/bin/{otoha-runtime,otohactl,otoha-studio}` 软链（内置 `libonnxruntime.so.1.24.4`，无需系统 `onnxruntime` 包）；
3. 将 Fcitx5 元数据写入 `~/.local/share/fcitx5/`，并自动探测发行版 Fcitx5 插件目录，仅对 `libotoha.so` 执行一次 `sudo install` 以便 `fcitx5-remote -r` 免注销热重载；
4. 校验并预解包默认基础 `.omp` 模型至 `~/.otoha/models/`（只读内置，离线装完即可打字）；
5. 注册并启动用户级 `systemd` 服务（`otoha-worker.service` 与 `otoha-update.timer`），随后在后台非阻塞触发一次 `otohactl update tick`，若有比基础包更新的签名模型会自动下载至 `~/.local/share/otoha/models/` 并热切换。

### 常用安装参数

- **无 root / 不可变发行版（Silverblue / Bazzite / SteamOS / NixOS）**：
  ```bash
  curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh -s -- --no-sudo
  ```
  将 `libotoha.so` 保留在 `~/.otoha/fcitx5/` 并写入 `~/.config/environment.d/60-otoha-fcitx5.conf`（保留系统插件目录），注销并重新登录桌面会话一次即可生效。
- **纯离线模式**（仅使用内置基础模型，关闭启动后自动联网追新）：
  ```bash
  curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh -s -- --offline
  ```
- **空气隔离离线安装**（提前放好归档、`SHA256SUMS.txt` 与 `.omp`）：
  ```bash
  sh install.sh --offline --offline-dir /path/to/offline-bundle
  ```

## 3. 在 Fcitx5 中启用

1. 打开 **Fcitx5 配置**（`fcitx5-configtool`），搜索并添加 **Otoha（音羽）**，即可直接开始中文整句输入。
2. 如刚安装完列表中尚未刷新，X11 下执行 `fcitx5 -r -d` 重载；KDE / Wayland 下可在系统设置「虚拟键盘」中重新选中 Fcitx5 或注销重登。
3. 可按需从应用菜单或终端启动 **Otoha Studio**（`otoha-studio`）管理方案、模型、用户习惯与统计图表。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/fcitx5-typing-light.png" alt="Arch Linux KDE Wayland 下 Fcitx5 otoha-light 候选窗实拍" />
  <figcaption>Linux 下原生 Fcitx5（otoha-light 主题）实际打字候选框</figcaption>
</figure>

## 4. 自动更新与卸载

### 程序与模型自动更新

- **模型自动热更新**：由 `otoha-update.timer` 定期或在 **Otoha Studio → 模型管理** 执行，下载的新版模型经过 OpenPGP + SHA-256 校验后落盘至 `~/.local/share/otoha/models/` 并优先启用，内置基础模型始终保留作离线回退。
- **Linux 主程序自动更新**：在 **Otoha Studio → 更新与公告** 或终端运行 `otohactl update download-app <ver> && otohactl update apply` 即可原子升级 `~/.otoha/current`：
  - 若新版 `libotoha.so` 与本机一致（大多数版本更新）或采用 `--no-sudo` 安装，全程**免密码静默原子切换**；
  - 仅在系统插件目录下的 `libotoha.so` 确实有变更时，弹出原生 Polkit（`pkexec`）或 `sudo` 授权更新单个插件文件；
  - 重启后自动校验新守护进程健康状态，若启动异常则**自动回滚至上一版本槽位**。
- 也可随时重跑 `install.sh` 覆盖升级（已存在基础或用户模型时会自动跳过 59 MiB 模型重下）。

### 卸载

```bash
curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh -s -- --uninstall
```

卸载会停用并清理 `systemd --user` 服务、`~/.otoha/`、`~/.local/bin/` 软链与 Fcitx5 插件文件；您的配置与用户模型保留在 `~/.config/otoha` 与 `~/.local/share/otoha`，如需彻底清空请手动删除。
