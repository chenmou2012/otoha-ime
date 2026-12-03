---
title: Linux（Fcitx5）安装
description: 在 Arch Linux、Ubuntu 24.04 / 26.04、Debian 13 与 Fedora 43 / 44 / 45 上通过官方 OpenPGP 签名软件源安装 Otoha、启用 systemd 服务并配置 Fcitx5。
---

# Linux（Fcitx5）安装

Linux 端提供原生 Fcitx5 5.1+ 插件 `fcitx5-otoha`，通过当前用户私有 Unix Domain Socket 连接 `otoha-runtime`，不依赖 `librime` 补丁，可与 `fcitx5-rime`、`fcitx5-chinese-addons` 同时启用。

我们托管了由官方发版主密钥（指纹 `4C84 4E31 16EB 18AF 6625 9AB8 F9DA 9C74 D4FC 34D0`）统一签名的多发行版软件源（`https://otoha-updates.xyber-nova.space/repos/`），覆盖 Arch Linux、Ubuntu 24.04 / 26.04、Debian 13 与 Fedora 43 / 44 / 45（`x86_64`），直接安装预编译二进制包，不需要本机编译。

## 1. 拆分包构成

所有发行版保持一致的 5 包结构：

| 包名 | 内容 |
| :--- | :--- |
| `otoha` | 元包，同时安装 `otoha-runtime`、`otoha-ctl`、`otoha-studio` 与 `fcitx5-otoha` |
| `otoha-runtime` | 本地 ONNX 推理与编排守护进程、`systemd` 用户服务单元（`otoha-worker.service`） |
| `otoha-ctl` | 必装控制面 `otohactl` 与 `systemd` 用户定时器（`otoha-update.service` / `otoha-update.timer`） |
| `otoha-studio` | 按需启动的 Tauri 2 图形控制面板（不含网络库，也不写全局开机自启） |
| `fcitx5-otoha` | 原生 Fcitx5 5.1+ 插件及 `otoha-light` / `otoha-dark` 候选框主题 |

Arch Linux 版直接复用官方 `[extra]` 源中的 `onnxruntime`；Ubuntu、Debian 与 Fedora 的 `otoha-runtime` 包内附微软官方 ONNX Runtime 1.24.4 私有动态库至 `/usr/lib/otoha/`（Fedora 为 `/usr/lib64/otoha/`），不会改动系统公共库目录。

神经网络 `.omp` 模型包不随系统包分发，装完主套件后在 **Otoha Studio** 内在线下载或离线导入即可。

## 2. 添加官方软件源并安装

### Arch Linux 及衍生发行版（pacman）

开启 `SigLevel = Required DatabaseRequired`，同时校验仓库索引与每个软件包的 OpenPGP 签名：

```bash
# 1. 导入并本地信任 Otoha 官方签名公钥
curl -fsSL https://otoha-updates.xyber-nova.space/repos/otoha-archive-keyring.asc | sudo pacman-key -a -
sudo pacman-key --lsign-key 4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0

# 2. 添加 [otoha] 软件源到 /etc/pacman.conf
sudo tee -a /etc/pacman.conf >/dev/null <<'EOF'

[otoha]
SigLevel = Required DatabaseRequired
Server = https://otoha-updates.xyber-nova.space/repos/archlinux/$arch
EOF

# 3. 同步索引并安装（pacman 会自动拉取官方 extra/onnxruntime）
sudo pacman -Syu otoha
```

::: tip 选择 ONNX Runtime 后端
如果系统尚未安装 `onnxruntime`，`pacman` 会提示选择提供者，桌面 CPU 使用直接选 `onnxruntime-cpu` 即可。
:::

### Ubuntu 24.04 / 26.04 · Debian 13（apt）

使用现代 DEB822 `.sources` 与独立 `Signed-By` 公钥环，不影响系统全局 APT 信任链：

```bash
# 1. 下载官方二进制公钥环
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://otoha-updates.xyber-nova.space/repos/otoha-archive-keyring.gpg \
  | sudo tee /etc/apt/keyrings/otoha.gpg >/dev/null

# 2. 写入软件源（自动匹配 Ubuntu 24.04 noble / 26.04 resolute / Debian 13 trixie）
. /etc/os-release
sudo tee /etc/apt/sources.list.d/otoha.sources >/dev/null <<EOF
Types: deb
URIs: https://otoha-updates.xyber-nova.space/repos/apt
Suites: ${VERSION_CODENAME}
Components: main
Architectures: amd64
Signed-By: /etc/apt/keyrings/otoha.gpg
EOF

# 3. 更新索引并安装
sudo apt update && sudo apt install -y otoha
```

### Fedora 43 / 44 / 45（dnf）

官方 `.repo` 文件默认同时开启软件包签名校验（`gpgcheck=1`）与仓库元数据签名校验（`repo_gpgcheck=1`）：

```bash
sudo curl -fsSL https://otoha-updates.xyber-nova.space/repos/rpm/otoha.repo \
  -o /etc/yum.repos.d/otoha.repo
sudo dnf install -y otoha
```

首次安装时 `dnf` 会展示官方签名公钥指纹（`4C84 4E31 16EB 18AF 6625 9AB8 F9DA 9C74 D4FC 34D0`），核对一致后确认导入即可。

## 3. 启动服务、配置 Fcitx5 与加载模型

```bash
# 1. 注册并启动用户级后台推理服务（完成首次联网授权后自动启用定时更新检查器）
otohactl service install
# 若只需手动启动推理服务：systemctl --user enable --now otoha-worker.service

# 2. 检查守护进程与服务运行状态
otohactl status
```

接着在 Fcitx5 中启用插件并加载模型：

1. 打开 **Fcitx5 配置**（`fcitx5-configtool`），搜索并添加 **Otoha（音羽）**。如果刚装完列表里还没出现，X11 下执行 `fcitx5 -r -d` 重载；KDE / Wayland 下可在系统设置「虚拟键盘」中重新选中 Fcitx5 或注销重登。
2. 配套悬浮窗主题在「附加组件 -> 经典用户界面 -> 主题」中设置，可选 `otoha-light`（极光浅色）或 `otoha-dark`（极光深色）；也可以打开「跟随系统浅色/深色设置」分别指定两套主题。
3. 启动 **Otoha Studio**（应用菜单或终端运行 `otoha-studio`），在 **模型管理** 里下载或导入 `.omp` 模型即可开始打字。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/fcitx5-typing-light.png" alt="Arch Linux KDE Wayland 下 Fcitx5 otoha-light 候选窗实拍" />
  <figcaption>Linux 下原生 Fcitx5（otoha-light 主题）实际打字候选框</figcaption>
</figure>

## 4. 升级与卸载

`.omp` 模型存放在 `~/.local/share/otoha/models/`，可直接在 **Otoha Studio -> 模型管理** 下载、校验并热切换。

主程序更新由系统包管理器负责，Otoha Studio 不会直接改写 `/usr` 下由包管理器托管的文件：

- **Arch Linux**：`sudo pacman -Syu`（卸载：`sudo pacman -Rns otoha`）
- **Ubuntu / Debian**：`sudo apt update && sudo apt upgrade`（卸载：`sudo apt remove otoha otoha-runtime otoha-ctl otoha-studio fcitx5-otoha`）
- **Fedora**：`sudo dnf upgrade`（卸载：`sudo dnf remove otoha otoha-runtime otoha-ctl otoha-studio fcitx5-otoha`）

升级后建议执行 `otohactl service restart`（或 `systemctl --user daemon-reload && systemctl --user restart otoha-worker.service`）以加载新版运行时。

## 5. 其他 Linux 发行版与源码构建

- 偏好在 Arch Linux 本机从源码打包时，可直接使用仓库内的 [`packaging/aur/otoha/PKGBUILD`](https://github.com/sakura-madoromi/otoha-ime/tree/main/packaging/aur/otoha) 运行 `makepkg -si`。
- Debian 12（Fcitx5 版本低于 5.1）、openSUSE、NixOS、ARM64 设备或其他发行版请参考 [从源码构建与测试](/spec/building-from-source) 编译并将二进制部署至 `~/.local/bin/` 后运行 `otohactl service install`（不需要 root 权限）。
