---
title: 从源码构建与测试
description: 在 Linux 与 Windows 上从 otoha-ime 源码编译 otoha-runtime、otoha-studio、fcitx5-otoha 插件与 Windows 安装包。
---

# 从源码构建与测试

以下命令均在产品仓 [`otoha-ime`](https://github.com/sakura-madoromi/otoha-ime) 根目录执行。

## 1. Linux 构建与检查

前置依赖：
- Rust（stable 工具链与 `clippy`）
- CMake、Ninja、C++20 编译器、`fcitx5` 开发头文件与 `nlohmann-json`
- Node.js 22+ 与 pnpm 12+
- Tauri 2 Linux 系统开发包：`webkit2gtk-4.1`、`gtk3`、`libayatana-appindicator`、`librsvg`

### Rust 守护进程、协议库与控制面（`otohactl`）

```bash
# 运行全部单元测试与集成测试
cargo test --locked -p otoha-protocol -p otoha-runtime -p otoha-ctl

# Clippy 静态检查
cargo clippy --locked --all-targets -p otoha-protocol -p otoha-runtime -p otoha-ctl -- -D warnings

# 1. 构建纯离线推理守护进程（确保未继承更新环境变量）
env -u OTOHA_UPDATE_BASE_URL -u OTOHA_UPDATE_PUBKEYS_JSON -u OTOHA_UPDATE_PGP_KEYS_JSON \
  cargo build --locked --release -p otoha-runtime

# 2. 单独向控制面 otohactl 注入官方更新服务与受信任 OpenPGP 公钥编译
OTOHA_UPDATE_BASE_URL="https://otoha-api.xyber-nova.space" \
OTOHA_UPDATE_PGP_KEYS_JSON="$(< packaging/aur/otoha/otoha-release-keys.json)" \
  cargo build --locked --release -p otoha-ctl --bin otohactl
```

### 原生 Fcitx5 插件

```bash
cmake -S frontends/fcitx5 -B frontends/fcitx5/build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX=/usr \
  -DBUILD_TESTING=ON
cmake --build frontends/fcitx5/build
ctest --test-dir frontends/fcitx5/build --output-on-failure
```

### Otoha Studio

```bash
(cd apps/studio && pnpm install --frozen-lockfile && pnpm build)

# Otoha Studio 不直接联网，无需也禁止注入更新 URL / PGP 公钥
cargo build --locked --release -p otoha-studio
```

### Arch Linux 容器打包验证

```bash
bash packaging/aur/verify-docker.sh
```

脚本会在干净的 `archlinux:latest` 容器中以非 root 用户跑完 `makepkg -sfc`、`namcap` 静态检查、安装启动 `otoha-runtime` 与 `libotoha.so` 加载测试。

## 2. Windows 10/11 构建安装包

前置依赖：
1. Visual Studio 2022 Build Tools：勾选「使用 C++ 的桌面开发」、C++ ATL（x86/x64）与 Windows 10/11 SDK；
2. Rust（MSVC 工具链）、Node.js 22+、pnpm、Git、CMake；
3. Inno Setup 6（`winget install JRSoftware.InnoSetup`）。

执行构建脚本：

```powershell
# 完整构建（隔离版 Rime + Weasel 0.17.4、Runtime、Studio 与 Inno Setup 安装包）
powershell -ExecutionPolicy Bypass -File packaging\windows\build-installer.ps1

# 首次编译完 Weasel 后，仅改动 Rust 或 Vue 前端时可跳过 Weasel 编译
powershell -ExecutionPolicy Bypass -File packaging\windows\build-installer.ps1 -SkipWeaselBuild
```

产物输出在 `packaging\dist\`，包含 `Otoha-Setup-0.4.1-x64.exe` 与配套 `.sha256` 文件。
