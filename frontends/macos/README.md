# Otoha 音羽输入法 — macOS 原生 InputMethodKit 版

macOS 版采用 **原生 Swift `InputMethodKit` 极薄前端 + `otoha-runtime` 本地守护进程 + `Otoha Studio` 控制面板** 架构，与系统输入法、鼠须管（Squirrel）及其他第三方输入法 100% 零冲突共存。

## 架构概览

```text
Otoha.app (~/Library/Input Methods/Otoha.app · 原生 InputMethodKit + 无焦点悬浮候选窗)
  │  Unix Domain Socket (0600 + getpeereid 同 UID 校验): ~/Library/Caches/otoha/worker.sock
  ▼  （套接字离线时静默自拉起内嵌 Contents/MacOS/otoha-runtime）
otoha-runtime (纯本地单核 CPU 推理 + OLEX v1 词库 + 配置中心 + 无模型待机态 + 零明文统计)
  ▲
  │
Otoha Studio (Tauri 2 + Vue 3 菜单栏与控制面板)
```

## 前置依赖

1. **Xcode Command Line Tools**（提供 `swiftc`、`codesign`、`sips`、`iconutil`）
2. **Rust 工具链**（`rustc` / `cargo`）
3. **ONNX Runtime**（加载神经模型时必需；若仅测试待机态可暂不安装）：

```bash
brew install onnxruntime
```

## 构建与安装

```bash
# 一键编译 Otoha.app（内嵌 otoha-runtime）并安装至 ~/Library/Input Methods/
bash frontends/macos/install.sh
```

若仅编译不安装：

```bash
bash frontends/macos/build.sh
```

## 构建控制面板（Otoha Studio）

```bash
(cd apps/studio && pnpm install --frozen-lockfile && pnpm tauri build)
```

## 卸载

```bash
bash frontends/macos/uninstall.sh
```
