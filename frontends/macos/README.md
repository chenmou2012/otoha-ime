# Otoha 音羽输入法 — macOS 原生 InputMethodKit 社区维护发行版

> [!NOTE]
> 本分支（`chenmou2012/otoha-mac`）是上游 [sakura-madoromi/otoha-ime](https://github.com/sakura-madoromi/otoha-ime) 的 **macOS 社区维护发行版**：核心推理引擎（纯 Rust Native SIMD / OMP v2.0）、OLP 词库与模型源与上游保持同步，并补充 macOS `launchd` 服务托管、双 App（`Otoha.app` + `Otoha Studio.app`）打包与 Homebrew Tap 分发。

macOS 版采用 **原生 Swift `InputMethodKit` 极薄前端 + `otoha-runtime` 统一本地守护进程 + 零网络 `otohactl` 控制面 + `Otoha Studio` 图形控制面板** 架构，与系统输入法及其他第三方输入法零冲突共存。

## 架构概览

```text
Otoha.app (~/Library/Input Methods/Otoha.app · 原生 InputMethodKit + 无焦点悬浮候选窗)
  │  热路径直连 Unix Domain Socket (0600 + getpeereid 同 UID 校验): ~/Library/Caches/otoha/worker.sock
  ▼  （套接字离线时非阻塞委托内嵌 Contents/MacOS/otohactl service ensure 拉起）
otoha-runtime (纯 Rust Native SIMD 推理 · OMP v2.0 · OLP/ORP · 内建 6 小时模型更新轮询 · 零明文统计)
  ▲
  │  Unix Domain Socket NDJSON
  ├── otohactl (零网络 CLI 壳与 macOS launchd LaunchAgent 服务管理)
  └── Otoha Studio.app (Tauri 2 + Vue 3 图形控制面板，零直接网络依赖)
```

## 推荐安装方式（Homebrew Cask，Apple Silicon）

```bash
# 1. 添加并信任社区 Homebrew Tap（新版 Homebrew 首次需 trust）
brew tap chenmou2012/otoha
brew trust chenmou2012/otoha

# 2. 一键安装 Otoha.app（输入法）+ Otoha Studio.app（控制面板）
# 当前版本使用 ad-hoc 签名，首次安装建议附加 --no-quarantine
brew install --cask --no-quarantine chenmou2012/otoha/otoha

# 升级至最新版
brew upgrade --cask chenmou2012/otoha/otoha
```

或从 [Releases](https://github.com/chenmou2012/otoha-mac/releases) 下载 `Otoha-<version>-macos-arm64.tar.gz`，解压后运行目录内的 `bash install-macos.sh`。

## 从源码构建

### 前置依赖

1. **Xcode Command Line Tools**（提供 `swiftc`、`codesign`、`sips`、`iconutil`）
2. **Rust 工具链**（`rustc` / `cargo`）
3. **Node.js 22+ 与 pnpm 12+**（仅构建 `Otoha Studio.app` 时需要）

> 自 `v0.5.0-rc.1` 起已全面切换为纯 Rust 原生推理后端（OMP v2.0），**不再需要安装 ONNX Runtime**。

### 常用构建命令

```bash
# 一键编译 Otoha.app（内嵌 otoha-runtime、otohactl 与默认基础模型）并安装至 ~/Library/Input Methods/
bash frontends/macos/install.sh

# 仅编译 Otoha.app（不安装）
bash frontends/macos/build.sh

# 一键构建并打包双 App 发行归档（Otoha.app + Otoha Studio.app + install-macos.sh + SHA256SUMS.txt）
bash frontends/macos/package-bundle.sh --version 0.5.0-rc.1-macos.1
```

## 卸载

- Homebrew 安装：`brew uninstall --cask chenmou2012/otoha/otoha`（彻底清除本地数据加 `--zap`）
- 脚本安装：`bash frontends/macos/uninstall-macos.sh`（彻底清除本地数据加 `--purge`）
