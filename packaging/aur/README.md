# Otoha Arch Linux AUR 打包说明

本目录维护 Arch Linux AUR 拆分包仓库 `pkgbase=otoha`（[`otoha/PKGBUILD`](./otoha/PKGBUILD)），一次源码编译同时产出 4 个二进制包：

| 子包名 | 定位 | 核心文件 |
| :--- | :--- | :--- |
| `otoha-runtime` | 本地推理与编排守护进程（OMP v1.0） | `/usr/lib/otoha/otoha-runtime`、`/usr/bin/otoha-runtime`、`/usr/lib/systemd/user/otoha-worker.service` |
| `otoha-studio` | 桌面系统托盘、在线模型管理与设置控制面板 | `/usr/bin/otoha-studio`、`/usr/share/applications/otoha-studio.desktop`、`/etc/xdg/autostart/otoha-studio.desktop`、应用图标 |
| `fcitx5-otoha` | 原生 Fcitx5 5.1+ 插件与 `otoha-light` / `otoha-dark` 主题 | `/usr/lib/fcitx5/libotoha.so`、`/usr/share/fcitx5/addon/otoha.conf`、`/usr/share/fcitx5/inputmethod/otoha.conf` |
| `otoha` | 完整套件元包（`arch=('any')`） | 依赖以上三者 |

神经网络 `.omp` 模型包不通过 AUR 分发，而是在安装完成后直接通过 **Otoha Studio** 在线下载（经内置双 OpenPGP 公钥与 SHA-256 校验）或离线导入。`otoha/otoha-release-keys.json` 中仅包含官方发版主密钥与离线冷备密钥的公开 ASCII Armored 公钥，供 `otoha-studio` 编译期注入。

## Docker 干净容器验收

```bash
bash packaging/aur/verify-docker.sh
```

脚本会在全新的 `archlinux:latest` 容器中以非 root 用户执行：
1. `makepkg -sfc` 构建全部 4 个 `.pkg.tar.zst`；
2. `namcap` 静态依赖、路径、权限与许可证检查；
3. `pacman -U` 安装并用 Arch 官方 `extra/onnxruntime-cpu` 启动 `/usr/bin/otoha-runtime serve --auto`，可选导入本地 `.omp` 模型验证 `compose("wshizgr") -> 我是中国人`、`diagnostics` 全绿及 `libotoha.so` 链接。

## 发版更新校验和与 `.SRCINFO`

```bash
cd packaging/aur/otoha
updpkgsums
makepkg --printsrcinfo > .SRCINFO
```
