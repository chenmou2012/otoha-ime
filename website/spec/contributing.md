---
title: 参与贡献与工程约定
description: Otoha 音羽输入法的平台维护者招募、工程边界、零网络依赖红线、本地提交前自检命令与贡献许可说明。
---

# 参与贡献与工程约定

欢迎提交缺陷报告、改进文档、贡献代码，或直接认领 **Windows（Tier 2）** / **macOS（Tier 3）** 平台维护（参见 [平台支持分级与维护者招募](/guide/platform-support)）。完整流程见仓库根目录 [`CONTRIBUTING.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/CONTRIBUTING.md)。

## 五项核心工程红线

1. **严守各组件的零网络与零依赖边界**
   - `otoha-session` 必须保持纯 Rust `std` 零外部 crate 依赖；
   - `otoha-runtime` 严禁引入任何网络、TLS、异步运行时或控制面依赖（`reqwest`、`hyper`、`rustls`、`tokio`、`curl`、`ureq`、`surf`、`isahc`、`otoha-ctl`），仅允许零网络的纯本地 `pgp` 库用于可选离线诊断分片加密；
   - `otoha-studio` 与各端输入法前端（`frontends/*`）严禁引入直接网络或 OpenPGP 依赖，所有联网与验签统一收口在 `crates/otoha-ctl`（`otohactl`）。
2. **严格区分本地习惯库与零明文统计边界**
   - 日志、诊断信息与 `stats.sqlite3` 仅允许保存句长桶、候选位次、方案名与延迟等脱敏聚合指标，严禁写入原始拼音串、汉字正文或窗口标题；
   - 习惯学习与按应用初始中英文记忆必须隔离在 `user_learning.db`（`0600`）中，并在严格无痕隐私模式（`privacy_mode = true`）下保持零读取、零写入与跨会话清零。
3. **保持 Windows 独立命名空间，永不污染官方小狼毫**
   - `packaging/windows/` 中的 5 组独立 COM GUID、注册表路径（`Software\Otoha\Weasel`）与用户目录（`%APPDATA%\OtohaRime`）不得回退到 `Software\Rime\Weasel`。
4. **Windows 脚本保留 UTF-8 BOM**
   - 编辑 `packaging/windows/{otoha-setup.iss,build-installer.ps1,build-weasel-otoha.ps1,uninstall.ps1}` 后须确认保留 `\xEF\xBB\xBF` 文件头，防止 Inno Setup 与 Windows PowerShell 5.1 解析中文乱码。
5. **源码注释使用清晰简体中文**
   - 解释设计意图、数据结构和边界条件，不在代码注释中写入易过时的跑分数字。

## 提交 PR 前的本地检查

```bash
# 1. 运行与 CI 同源的零网络依赖与发布一致性自检
./tools/check-release-consistency.sh --check-zero-net

# 2. Rust 全工作区测试与 Clippy
cargo test --locked --workspace
cargo clippy --locked --all-targets --workspace -- -D warnings

# 3. Studio 前端构建（改动 apps/studio/ 时运行）
(cd apps/studio && pnpm install --frozen-lockfile && pnpm build)

# 4. 更新服务类型检查与单测（改动 services/update-server/ 时运行）
(cd services/update-server && pnpm install --frozen-lockfile && pnpm typecheck && pnpm test)

# 5. 文档站同步、类型检查与构建（改动 website/ 或 docs/ 时运行）
(cd website && pnpm sync && pnpm typecheck && pnpm build)
```

## 贡献许可（Inbound = Outbound）

向 `otoha-ime` 提交代码默认按仓库主许可证（`GPL-3.0-or-later`）授权发布。协作与讨论请遵守 [`CODE_OF_CONDUCT.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/CODE_OF_CONDUCT.md)。
