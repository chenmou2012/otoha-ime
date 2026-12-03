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

## 快速安装（推荐：免受 Gatekeeper 浏览器隔离拦截）

由于当前开源预编译包采用本地 ad-hoc 签名（暂未购买付费 Apple 公证），通过终端一键安装或 Homebrew 安装可天然避免浏览器 `com.apple.quarantine` 拦截：

### 方式 1：终端一键安装（Apple Silicon / macOS 14+，强制校验 SHA-256）

```bash
curl -fsSL https://raw.githubusercontent.com/sakura-madoromi/otoha-ime/main/packaging/macos/install-release.sh | bash
```

### 方式 2：Homebrew Cask

仓库提供标准 Cask 模板 [`packaging/macos/homebrew/otoha.rb`](../packaging/macos/homebrew/otoha.rb)，同步至 Homebrew Tap 后即可安装：

```bash
brew install --cask <owner>/tap/otoha
```

> 注：若安装后首次打开仍遇 Gatekeeper 拦截，可执行下方「方式 3」中的 `xattr` 命令解除隔离。Intel Mac 用户请参考下方「开发者从源码构建」在本地编译安装。

### 方式 3：手动下载 GitHub Release `.pkg` / `.tar.gz`

若通过浏览器从 GitHub Releases 下载了未公证的 `.pkg` 或 `.tar.gz` 并遇到 macOS Gatekeeper 提示「已损坏 / 无法验证开发者」，请先清除下载隔离属性后再打开：

```bash
# 打开 .pkg 安装器前清除隔离属性
xattr -d com.apple.quarantine ~/Downloads/Otoha-*-macos-*.pkg

# 若为手动解压拷贝，安装后清除目标 .app 隔离属性
xattr -dr com.apple.quarantine "/Applications/Otoha Studio.app" "$HOME/Library/Input Methods/Otoha.app"
```

安装完成后，在 **「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」** 中添加 **「Otoha 音羽输入法」** 即可（原生支持 Mac 键盘 `中/英` Caps Lock、`Control+Space`、`🌐` 地球键切换）。

## 本地目录约定

| 用途 | 默认路径 |
| :--- | :--- |
| 输入法组件 | `~/Library/Input Methods/Otoha.app`（`.pkg` 安装为 `/Library/Input Methods/Otoha.app`） |
| 控制面板 | `/Applications/Otoha Studio.app` |
| 登录自启服务 | `~/Library/LaunchAgents/dev.otoha.worker.plist` |
| 本地 IPC 套接字 | `~/Library/Caches/otoha/worker.sock` |
| 配置文件与词库 | `~/.config/otoha/`、`~/.local/share/otoha/`（与 Linux 保持统一约定） |

## 开发者从源码构建

### 前置依赖

1. **Xcode Command Line Tools**（提供 `swiftc`、`codesign`、`sips`、`iconutil`、`pkgbuild`）
2. **Rust 工具链**（`rustc` / `cargo`）与 **Node.js + pnpm**（仅构建 Otoha Studio 时需要）
3. **微软官方独立 ONNX Runtime**（零 Homebrew 外部依赖，支持跨机打包分发）：

```bash
bash packaging/macos/fetch-ort-macos.sh
```

> 注意：Homebrew 安装的 `onnxruntime` 动态链接了数十个 `/opt/homebrew/opt/*` 库，仅限本机开发测试，**不可直接打包分发给其他 Mac**。

### 构建并安装输入法（含 LaunchAgent 自启）

```bash
# 拉取独立 ORT、编译 Otoha.app（内嵌 otoha-runtime）并安装至 ~/Library/Input Methods/
bash macos/build.sh --fetch-ort
bash macos/install.sh --skip-build
```

### 打包统一分发包（`.pkg` + `.tar.gz` + `SHA256SUMS`）

```bash
bash packaging/macos/build-pkg.sh
```

## 卸载

可通过 **Otoha Studio → 更新与公告 → 卸载 Otoha** 图形界面一键卸载，或在终端执行：

```bash
bash macos/uninstall.sh --with-studio        # 卸载程序，保留个人模型与配置
bash macos/uninstall.sh --with-studio --purge # 彻底清除全部本地数据
```
