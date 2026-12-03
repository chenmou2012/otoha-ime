---
title: 参与贡献与工程约定
description: Otoha 音羽输入法的工程边界、编码约定、本地自检命令与许可说明。
---

# 参与贡献与工程约定

欢迎通过 Issue 反馈问题、改进文档或提交 Pull Request。完整指南见仓库根目录 [`CONTRIBUTING.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/CONTRIBUTING.md)，下面是开发时需要守住的五项基本约定：

1. 推理引擎与前端不引入网络依赖。禁止向 `otoha-runtime`、`otoha-protocol`、`fcitx5`、`common` 或 `rime` 引入 `reqwest`、`hyper`、`rustls`、`tokio`、`pgp` 等网络或异步运行时库。CI 已配置 `cargo tree -p otoha-runtime` 检查，违背时直接失败。
2. 不落盘用户输入明文。本地打字统计只允许记录句长桶、候选位次、方案名和耗时等脱敏聚合数据，禁止写入原始拼音串、上屏汉字或应用窗口标题。
3. Windows 隔离命名空间不污染官方小狼毫。`packaging/windows/` 中的 5 组独立 COM GUID、注册表路径（`Software\Otoha\Weasel`）与用户目录（`%APPDATA%\OtohaRime`）不能退回 `Software\Rime\Weasel`。
4. Windows 脚本保留 UTF-8 BOM。修改 `packaging/windows/{otoha-setup.iss,build-installer.ps1,build-weasel-otoha.ps1,uninstall.ps1}` 后须确认保留 `\xEF\xBB\xBF` 文件头，防止 Inno Setup 与 Windows PowerShell 5.1 出现中文乱码。
5. 源码注释统一使用简体中文，说明设计意图、数据结构和边界条件，不在注释里写性能数字宣称。

## 提交 PR 前的本地检查

```bash
# 1. 验证 otoha-runtime 无网络依赖
cargo tree -p otoha-runtime | grep -iE '\b(reqwest|hyper|rustls|tokio|ureq|surf|isahc|pgp)\b' && exit 1 || echo "OK"

# 2. Rust 全工作区测试与 Clippy
cargo test --locked -p otoha-protocol -p otoha-runtime -p otoha-studio
cargo clippy --locked --all-targets --workspace -- -D warnings

# 3. Studio 前端构建
(cd studio && pnpm install --frozen-lockfile && pnpm build)

# 4. 更新服务单测（改动 services/update-server/ 时运行）
(cd services/update-server && pnpm install --frozen-lockfile && pnpm typecheck && pnpm test)

# 5. 文档站类型检查与死链构建（改动 website/ 或 docs/ 时运行）
(cd website && pnpm install --frozen-lockfile && pnpm typecheck && pnpm build)
```

## 贡献许可（Inbound = Outbound）

向 `otoha-ime` 提交代码默认按所在模块现有许可证发布（主体产品代码为 `GPL-3.0-or-later`，历史 Rime 桥接补丁为 `LGPL-2.1-or-later`）。社区交流请遵守 [`CODE_OF_CONDUCT.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/CODE_OF_CONDUCT.md)。
