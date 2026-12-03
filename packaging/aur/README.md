# Otoha Arch Linux AUR 打包说明

本目录维护 Arch Linux AUR 拆分包仓库 `pkgbase=otoha`（[`otoha/PKGBUILD`](./otoha/PKGBUILD)），一次源码编译同时产出 5 个二进制包：

| 子包名 | 定位 | 核心文件 |
| :--- | :--- | :--- |
| `otoha-runtime` | 本地推理与编排守护进程（OMP v1.0，零网络依赖） | `/usr/lib/otoha/otoha-runtime`、`/usr/bin/otoha-runtime`、`/usr/lib/systemd/user/otoha-worker.service` |
| `otoha-ctl` | 必装统一控制面与定时更新器（唯一注入更新地址与 OpenPGP 公钥） | `/usr/bin/otohactl`、`/usr/lib/systemd/user/otoha-update.service`、`/usr/lib/systemd/user/otoha-update.timer` |
| `otoha-studio` | 按需启动的桌面图形控制面板（零直接网络依赖，不写全局自启） | `/usr/bin/otoha-studio`、`/usr/share/applications/otoha-studio.desktop`、应用图标 |
| `fcitx5-otoha` | 原生 Fcitx5 5.1+ 插件与 `otoha-light` / `otoha-dark` 主题 | `/usr/lib/fcitx5/libotoha.so`、`/usr/share/fcitx5/addon/otoha.conf`、`/usr/share/fcitx5/inputmethod/otoha.conf` |
| `otoha` | 完整套件元包（`arch=('any')`） | 依赖以上四者 |

神经网络 `.omp` 模型包不通过 AUR 分发，而是在安装完成后直接通过 `otohactl`（或 **Otoha Studio** 图形界面）在线下载（经内置双 OpenPGP 公钥与 SHA-256 校验）或离线导入。`otoha/otoha-release-keys.json` 中仅包含官方发版主密钥与离线冷备密钥的公开 ASCII Armored 公钥，仅在 `otoha-ctl` 编译期注入。

## Docker 干净容器验收

```bash
bash packaging/aur/verify-docker.sh
```

脚本会在全新的 `archlinux:latest` 容器中以非 root 用户执行：
1. `makepkg -sfc` 构建全部 5 个 `.pkg.tar.zst`；
2. `namcap` 静态依赖、路径、权限与许可证检查；
3. `pacman -U` 安装并校验 `/usr/bin/otohactl` 与 `/usr/bin/otoha-studio` 的编译期密钥隔离边界，使用 Arch 官方 `extra/onnxruntime-cpu` 启动守护进程并验证 `otohactl status/snapshot/update tick/model import/doctor`、`compose("wshizgr") -> 我是中国人` 及 `libotoha.so` 链接。

## 发版更新校验和与 `.SRCINFO`

```bash
cd packaging/aur/otoha
updpkgsums
makepkg --printsrcinfo > .SRCINFO
```
