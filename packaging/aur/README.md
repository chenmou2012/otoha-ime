# Otoha Arch Linux AUR 分包说明

本项目面向 `https://github.com/sakura-madoromi/otoha-ime` 采用 **2 个 AUR 仓库** 的清晰分层设计（代码与模型权重解耦，零 `librime` / `fcitx5-rime` 补丁冲突）：

## 1. `pkgbase=otoha`（Split Package，`GPL-3.0-or-later`）

位于 [`otoha/PKGBUILD`](./otoha/PKGBUILD)，一次源码编译同时产出 4 个二进制包：

| 子包名 | 定位 | 核心文件 |
| :--- | :--- | :--- |
| `otoha-runtime` | 推理与编排守护进程（支持 OMP v1.0 自包含模型包） | `/usr/lib/otoha/otoha-runtime`、`/usr/bin/otoha-runtime`、`/usr/lib/systemd/user/otoha-worker.service` |
| `otoha-studio` | 桌面系统托盘与精密控制面板 | `/usr/bin/otoha-studio`、`/usr/share/applications/otoha-studio.desktop`、`/etc/xdg/autostart/otoha-studio.desktop`、应用图标 |
| `fcitx5-otoha` | 原生直连 Fcitx5 5.1+ 插件（零冲突共存） | `/usr/lib/fcitx5/libotoha.so`、`/usr/share/fcitx5/addon/otoha.conf`、`/usr/share/fcitx5/inputmethod/otoha.conf` |
| `otoha` | 完整套件元包（`arch=('any')`） | 依赖以上三者，可选依赖 `otoha-model-pro` |

## 2. `otoha-model-pro`（自包含 OMP v1.0 模型包，`Apache-2.0` + `GPL-3.0-or-later`，`arch=('any')`）

位于 [`otoha-model-pro/PKGBUILD`](./otoha-model-pro/PKGBUILD)，拉取 `.omp` 单文件归档并解压安装至 `/usr/share/otoha/models/<model_id>/`（内含神经模型 3 部件、`lexicon.olex` 经典词库、`manifest.json` 与双许可证文件）。模型与词库独立升级时不触发任何 C++/Rust 重编译；未安装模型包时，`otoha-runtime` 会以无模型待机模式正常启动，支持在 Otoha Studio 中直接导入 `.omp` 文件并即时热激活。

## Docker 干净容器全流程验收

```bash
bash packaging/aur/verify-docker.sh
```

脚本会在全新的 `archlinux:latest` 容器中以非 root 用户执行：
1. `makepkg -sfc` 真实构建全部 5 个 `.pkg.tar.zst`；
2. `namcap` 静态合规审计（依赖、路径、权限与许可证）；
3. `pacman -U` 安装并调用 Arch 官方 `extra/onnxruntime-cpu` 实测拉起 `/usr/bin/otoha-runtime serve --auto`，校验 `compose("wshizgr") → 我是中国人`、`diagnostics` 全绿与 `libotoha.so` 加载。

## 正式发布前更新校验和与 `.SRCINFO`

```bash
cd packaging/aur/otoha && updpkgsums && makepkg --printsrcinfo > .SRCINFO
cd packaging/aur/otoha-model-pro && updpkgsums && makepkg --printsrcinfo > .SRCINFO
```
