---
title: 从源码构建与测试
description: 在 Linux、Windows 与 macOS 上从 otoha-ime 源码编译 otoha-runtime、otoha-studio、原生输入法前端与平台安装包。
---

# 从源码构建与测试

以下命令均在产品仓 [`otoha-ime`](https://github.com/sakura-madoromi/otoha-ime) 根目录执行。

## 1. Linux 构建与检查

前置依赖：
- Rust（stable 工具链与 `clippy`）
- CMake、Ninja、C++20 编译器、`fcitx5` 开发头文件与 `nlohmann-json`
- Node.js 22+ 与 pnpm 12+
- Tauri 2 Linux 系统开发包：`webkit2gtk-4.1`、`gtk3`、`libayatana-appindicator`、`librsvg`

### Rust 守护进程与协议库

```bash
# 运行全部单元测试与集成测试
cargo test --locked -p otoha-protocol -p otoha-runtime

# Clippy 静态检查
cargo clippy --locked --all-targets -p otoha-protocol -p otoha-runtime -- -D warnings

# Release 构建
cargo build --locked --release -p otoha-runtime
```

### 原生 Fcitx5 插件

```bash
cmake -S fcitx5 -B fcitx5/build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX=/usr \
  -DBUILD_TESTING=ON
cmake --build fcitx5/build
ctest --test-dir fcitx5/build --output-on-failure
```

### Otoha Studio

```bash
(cd studio && pnpm install --frozen-lockfile && pnpm build)

# 如需内置官方更新服务与受信任 OpenPGP 公钥，构建前导出对应环境变量
export OTOHA_UPDATE_BASE_URL="https://otoha-api.xyber-nova.space"
export OTOHA_UPDATE_PGP_KEYS_JSON='{"4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0":"-----BEGIN PGP PUBLIC KEY BLOCK-----..."}'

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

## 3. macOS 14+ 构建与打包

前置依赖：
1. Xcode Command Line Tools（提供 `swiftc`、`codesign`、`sips`、`iconutil`、`pkgbuild`、`vtool`）；
2. Rust（stable 工具链与 `clippy`）、Node.js 22+ 与 pnpm 12+；
3. ONNX Runtime：Apple Silicon 可通过 `bash packaging/macos/fetch-ort-macos.sh` 自动拉取微软官方独立 `libonnxruntime.dylib`（零 Homebrew 外部依赖）；Intel Mac 本地开发可通过 `brew install onnxruntime` 提供本机运行库。

```bash
# 1. 拉取独立 ONNX Runtime（Apple Silicon）并编译安装 Otoha.app + LaunchAgent
bash packaging/macos/fetch-ort-macos.sh
bash macos/install.sh

# 2. 运行 Swift IPC 冒烟测试与 Rust 工作区测试
cargo test --locked --workspace --lib --tests
cargo clippy --locked --all-targets --workspace -- -D warnings

# 3. 构建统一分发包（.pkg、.tar.gz 与 SHA256SUMS，输出位于 packaging/macos/dist/）
bash packaging/macos/build-pkg.sh
```
