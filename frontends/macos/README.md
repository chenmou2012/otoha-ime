# Otoha 音羽输入法 — macOS 原生 InputMethodKit 版

> [!WARNING]
> **Unmaintained / 停止官方维护（仅限社区认领）**
>
> 自 `v0.5.0-rc.1` 起，Otoha 官方精力全面聚焦于 **Linux Fcitx5** 单一主力平台。本目录保留早期 Swift / InputMethodKit 实验性前端源码骨架供社区开发者认领与继续推进，但**已移出官方 CI、Release 流水线与发版验证矩阵**，不提供预编译安装包，亦不保证当前主分支可直接编译或运行。
>
> 如需认领 macOS 平台维护，请参阅官网 [平台支持说明](https://otoha.xyber-nova.space/guide/platform-support) 或提交维护者认领 Issue。

macOS 版采用 **原生 Swift `InputMethodKit` 极薄前端 + `otoha-runtime` 本地守护进程 + `otohactl` 控制面 + 按需启动的 `Otoha Studio` 图形薄壳** 架构，与系统输入法、鼠须管（Squirrel）及其他第三方输入法零冲突共存。

## 架构概览

```text
Otoha.app (~/Library/Input Methods/Otoha.app · 原生 InputMethodKit + 无焦点悬浮候选窗)
  │  热路径直连 Unix Domain Socket (0600 + getpeereid 同 UID 校验): ~/Library/Caches/otoha/worker.sock
  ▼  （套接字离线时非阻塞委托内嵌 Contents/MacOS/otohactl service ensure 拉起）
otoha-runtime (纯本地单核 CPU 推理 + OLEX v1 词库 + 主配置落盘 + 无模型待机态 + 零明文统计)
  ▲
  │
otohactl (必装控制面、launchd LaunchAgent 服务与 6 小时定时更新器、唯一联网验签二进制)
  ▲  子进程 --json / --json-stream 透传
  │
Otoha Studio (按需启动的 Tauri 2 + Vue 3 图形控制面板，零直接网络依赖)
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
