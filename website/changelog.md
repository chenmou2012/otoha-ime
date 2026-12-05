---
title: 更新日志（Changelog）
description: Otoha 音羽输入法各正式版本与主分支 V2 演进记录，包含新增能力、关键变更、问题修复与已知限制。
---

# 更新日志（Changelog）

本页记录 Otoha 音羽输入法的版本变更。未发版条目明确标为 **Unreleased**（仅存在于主分支源码，尚未打包为二进制安装器），已发布二进制请以 [下载中心](/download) 公布的当前版本为准。

## Unreleased（主分支 V2 演进）

> [!NOTE] 当前状态说明
> 以下能力正在 `otoha-ime` 主分支迭代并随下一正式版本统一发布；当前公开发布的二进制安装包仍为 `v0.4.2-rc.1`。

### 新增（Added）
- **纯 Rust 原生 SIMD 推理后端**：摆脱对第三方推理运行时重型动态库的依赖，内置 x86_64（AVX-512 / AVX2）与 ARM64（NEON）原生算子、W4A8 / W8A8 量化内核与 4 核 `HybridSpinPool` 调度器，实现约 `1.07 ms` 级带前文尾键 `P50` 延迟与 `64 MiB` 级单核峰值内存。
- **V2 上下文感知推理链路**：支持前置因果上下文编码器（Context Encoder）与环绕文本（Surrounding Text）接入，结合 `Null-KV` 零成本退化机制，在有/无前文场景间自动平滑切换。
- **模块化三包规范与 CLI**：引入 [`OMP v2.0`](/spec/omp-v2)（`weights.safetensors`，支持不含词库的纯 `Apache-2.0` 神经权重包）、[`OLP v1.0`](/spec/olp-v1) 独立领域词库包与 [`ORP v1.0`](/spec/orp-v1) 可编程规则包；`otohactl` 新增 `lexicon` 与 `rule` 子命令组。
- **纯标准库共享会话层 `otoha-session`**：零外部 crate 依赖，通过稳定 C99 ABI 向各平台前端统一提供按键状态机、Tab 整句轮换、环绕文本窗口、标点顶屏与离线工具箱能力。
- **可选本地 OpenPGP 加密诊断语料采集（默认关闭）**：新增 `otohactl trace` 子命令与 Studio 10 秒倒计时高危确认弹窗，推理端仅使用用户公钥在本地加密，全栈零私钥接触，内置敏感词与隐私应用拦截。
- **显式三级平台支持制度与文档站重制**：明确区分 Linux（Tier 1 主力）、Windows（Tier 2 次级）与 macOS（Tier 3 实验占位），上线交互式 `OtohaBench v1.5` 四视图 Pareto 对比图、Diátaxis 分层文档与完整 [`otohactl` 命令行参考](/spec/cli-reference)。

### 已知问题与延后事项（Known Issues & Deferred）
- **部分应用未向输入法暴露光标前文**：Linux 下部分基于 Electron / Chromium 的应用（如 QQ 等）尚未完整实现 Fcitx5 `SurroundingText` 协议，在这些窗口内 Otoha 会自动退化为仅依赖本机短程历史窗口进行消歧，不会影响基础整句输入。
- **V2 正式二进制安装包与 `Otoha V2 Pro` 权重**：正在收官训练与跨平台实机回归，完成后将随 V2 正式版统一发布安装包与官方 `.omp` 归档。

---

## v0.4.2-rc.1（2026-12-05）

当前公开发布版本。安装包校验与下载见 [下载中心](/download) 与 [GitHub Release](https://github.com/sakura-madoromi/otoha-ime/releases/tag/v0.4.2-rc.1)。

### 新增（Added）
- **跨发行版便携安装与原子热更新**：新增统一安装脚本 `install.sh`（支持 Arch、Ubuntu/Debian、Fedora、openSUSE 及不可变发行版 `--no-sudo`），替代旧的 AUR / APT / RPM 发行版仓维护模式，并引入三端原子槽位热更新与自动回滚机制。
- **新版旗舰基础模型 `otoha-20261205h`**：全平台安装包内置模型升级至 7E4D `d=256` + `Conv5` + `ResMix` + 三窗双端 Engram 在策略 DPO 旗舰版（`otoha-20261205h.omp`）。
- **本地纠错驱动习惯学习与严格无痕隐私模式（ZDR）**：新增 `user_learning.db`（`0600` 权限）独立学习库、按应用初始中英文记忆、`Ctrl+Delete` / `Shift+Delete` 原地遗忘与一键物理清除；新增 `otohactl privacy on/off` 与托盘/Studio 无痕模式开关。
- **输入体验增强**：新增软模糊音先验、中英混输、拼写容错、符号与动态短语，以及本地统计分享图导出。

### 变更（Changed）
- **运行时推理加速**：接入模型清单 5 项推荐解码参数（`beam_width = 0` 自动跟随模型推荐）、多架构 SIMD 分发、多束融合投影与零拷贝 KV Cache，单核长句 `P95` 延迟降低 `21%–25%`。
- **单字排序行为收敛**：单字候选固定按词库字频排序，移除历史 `short_lexicon` 配置项。
- **控制面与前端重构**：新增独立控制面 `otohactl` / `otoha-launch`，Otoha Studio 瘦身为经由 `otohactl` 通信的薄壳界面，在 CI 中强化对 `otoha-runtime` 与 `otoha-studio` 的零直接网络依赖审计。

### 修复（Fixed）
- **Windows Weasel 前缀上屏缺陷**：修复选中部分前缀候选时顶部编码行重复拼接原始后缀与尾随 `^` 的问题，并归集 VC++ 2015–2022 应用本地运行库，避免缺失运行库导致无法加载。
- **多端并发与边界缺陷**：修复任务锁释放、短语去重、隐私模式残余缓存清理以及多平台服务模板路径一致性问题。

---

## v0.4.1（2026-12-03）

### 变更与修复（Changed & Fixed）
- 新增短词传统词库远程特性开关，方便按需调整短词候选策略。
- 合入早期 macOS InputMethodKit 实验性前端骨架及运行时/Studio 基础适配。
- 新增 `tools/check-release-consistency.sh` 发版一致性自检脚本，并为历史 APT 软件源启用 `Acquire-By-Hash=yes`。
- 修复全端多项启动与配置边界问题。

---

## v0.4.0（2026-12-02）

### 新增（Added）
- **首个正式架构重构版本**：提平产品仓目录结构，落地 [`OMP v1.0`](/spec/omp-v1)（`tar + zstd` + 强制 SHA-256 校验）模型包标准。
- **双签名更新目录与开源遥测服务**：引入 OpenPGP 主/冷备双私钥离线签名的多版本更新目录、开源 `services/update-server/` 与 6 字段匿名活跃统计（默认关闭）。
- **独立隔离 Windows 安装包与全新视觉**：推出不污染官方小狼毫的隔离版 Weasel + Inno Setup 安装器、极光青蓝矢量图标与深浅悬浮窗主题，并发布三阶段 DPO 模型 `otoha-20261202y`。
