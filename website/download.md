---
title: 下载中心
description: 获取 Otoha 音羽输入法 Linux（Tier 1）一键部署命令、Windows（Tier 2）安装包，或查看 macOS（Tier 3）维护者认领入口。
---

# 下载中心

Otoha 将 **Linux 作为 Tier 1 主力平台**优先保障；Windows 为 Tier 2 次级支持，macOS 为 Tier 3 实验占位并正在招募平台维护者。详见 [平台支持分级与维护者招募](/guide/platform-support)。

<DownloadMatrix />

## 安装后的启用步骤

1. **Linux（Tier 1）**：脚本会自动部署内置模型并启用 `systemd --user` 服务；在 Fcitx5 配置（`fcitx5-configtool`）中添加 **Otoha（音羽）** 即可直接打字。详细发行版依赖见 [Linux 安装指南](/guide/install-linux)。
2. **Windows（Tier 2）**：完成向导后按 `Win + Space` 切换到 **Otoha 音羽输入法**，默认自带基础模型。详见 [Windows 安装指南](/guide/install-windows)。
3. **切换模型与扩展包**：随时打开 **Otoha Studio → 推理引擎** 或运行 `otohactl model` 切换 `.omp` 模型、挂载 SAE 特征补丁、导入离线 `.olp` 词库与 `.orp` 规则包，详见 [模型选型与官方 .omp 卡](/models/catalog)。
4. **独立核验下载完整性**：如需手工复核安装包 SHA-256 或线上更新目录的 GPG 签名，参见 [独立校验指南](/security/verification)。
