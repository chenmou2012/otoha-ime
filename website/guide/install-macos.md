---
title: macOS 安装与卸载
description: macOS 14+（Apple Silicon）安装 Otoha 音羽输入法、Gatekeeper 隔离处理、LaunchAgent 开机自启、升级与卸载指南。
---

# macOS 安装与卸载

macOS 版采用原生 Swift **InputMethodKit** 前端（`Otoha.app`）搭配本地守护进程 `otoha-runtime` 与 **Otoha Studio** 控制面板，与系统简体拼音、鼠须管（Squirrel）及其他第三方输入法零冲突共存。

官方预编译安装包面向 **macOS 14（Sonoma）及以上、Apple Silicon（M 系列芯片）**，内嵌微软官方独立 ONNX Runtime（零 Homebrew 外部依赖）。Intel Mac 请参阅 [从源码构建与测试](/spec/building-from-source)。

## 1. 安装方式

### 方式一：终端一键安装（推荐，免浏览器隔离拦截）

由于当前开源预编译包采用本地 ad-hoc 签名（暂未购买付费 Apple 公证），通过终端一键脚本下载并强制校验 SHA-256，可天然避免浏览器打上 `com.apple.quarantine` 隔离属性：

```bash
curl -fsSL https://raw.githubusercontent.com/sakura-madoromi/otoha-ime/main/packaging/macos/install-release.sh | bash
```

脚本会自动完成：
1. 下载对应版本的 `Otoha-<版本>-macos-arm64.tar.gz` 与 `SHA256SUMS-macos-arm64.txt` 并强制核验 64 位 SHA-256；
2. 安装 `Otoha.app` 至 `~/Library/Input Methods/`、`Otoha Studio.app` 至 `/Applications/`（无写权限时回退 `~/Applications/`），并在 `~/.local/bin/otoha-runtime` 建立单源软链接；
3. 写入并启动用户级 `LaunchAgent`（`~/Library/LaunchAgents/dev.otoha.worker.plist`），开机自动预热推理守护进程；
4. 刷新 LaunchServices 与 TIS 输入源缓存。

### 方式二：手动下载 `.pkg` / `.tar.gz`

可从 [GitHub Releases](https://github.com/sakura-madoromi/otoha-ime/releases) 下载 `Otoha-<版本>-macos-arm64.pkg`。若浏览器下载后双击遇到系统提示「已损坏 / 无法验证开发者」，先在终端清除下载隔离属性后再打开：

```bash
xattr -d com.apple.quarantine ~/Downloads/Otoha-*-macos-arm64.pkg
```

若为手动解压 `.tar.gz` 拷贝安装，安装完成后执行：

```bash
xattr -dr com.apple.quarantine "/Applications/Otoha Studio.app" "$HOME/Library/Input Methods/Otoha.app"
```

### 方式三：Homebrew Cask

维护者同步 Tap 后可通过标准 Cask 命令安装（模板位于仓库 `packaging/macos/homebrew/otoha.rb`）：

```bash
brew install --cask <owner>/tap/otoha
```

## 2. 在系统设置中启用输入法

1. 打开 **系统设置 -> 键盘 -> 文字输入 -> 输入法 -> 编辑…**；
2. 点击左下角 `+`，在「简体中文」下选择 **Otoha 音羽输入法** 并添加（若列表未及时刷新，注销并重新登录当前 macOS 会话即可）；
3. 打开 **Otoha Studio -> 模型管理**，下载并启用推荐的 `.omp` 模型包（如 `otoha-20261202y`）。

::: tip 中英文切换习惯
macOS 版遵循原生系统切换方式，支持 Mac 键盘 `中/英`（Caps Lock）、`Control + Space`、`🌐` 地球键以及菜单栏切换，同时在光标旁短暂弹出 `中` / `英` 模式气泡，不占用单独 `Shift` 键。
:::

## 3. 版本升级

在 **Otoha Studio -> 更新与公告** 中开启联网检测后，发现新版程序时可直接下载并校验 `.pkg` 安装包，点击「打开安装器升级」后 Studio 会自动清除该安装包隔离属性并拉起系统安装器完成覆盖升级，已下载的模型、用户短语和个人配置均会完整保留。

也可以重新执行「终端一键安装」命令直接覆盖升级。

## 4. 卸载

有以下两种入口，卸载时不会影响系统自带输入法或鼠须管：

1. **Otoha Studio 图形卸载**：在 **更新与公告** 页面底部展开卸载入口，弹出原生 macOS 对话框可自主选择「卸载并保留模型」或「彻底清除数据」。系统级目录需要管理员授权；若取消授权将立即中止卸载，不会误删个人数据。
2. **终端脚本卸载**：

```bash
# 卸载输入法、控制面板与 LaunchAgent（保留 ~/.config/otoha 与 ~/.local/share/otoha）
bash macos/uninstall.sh --with-studio

# 卸载并彻底清除个人配置、已下载模型与统计数据
bash macos/uninstall.sh --with-studio --purge
```
