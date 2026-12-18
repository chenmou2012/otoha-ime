---
title: 更新日志（Changelog）
description: Otoha 音羽输入法各正式版本演进记录，包含架构重构、新模型、SAE 开放定制生态、关键变更与问题修复。
---

# 更新日志（Changelog）

本页记录 Otoha 音羽输入法的版本变更。已发布二进制请以 [下载中心](/download) 公布的当前版本为准。

## v0.5.0-rc.2（2026-12-18）

聚焦桌面视觉交互、Fluent 2 候选框动效与双拼细节打磨的第二个候选发布版本（Linux Fcitx5 便携包随附 `libotoha.so` 与 `libotohaui.so`）。

### 新增（Added）
- **纯 Rust Fluent 2 流畅候选框插件（`fcitx5-otoha-ui` / `otoha-ui-renderer`）**：在 KDE Plasma Wayland（`zwp_input_panel_v1`）与 X11 / XWayland 下提供零 Qt/GTK 依赖的高帧率候选框渲染，支持临界阻尼物理弹簧面板形变与胶囊滑轨、预编辑光标弹簧跟随、首帧直显与 75 ms 极短退场淡出、`±4 px` 极轻翻页方向动效、候选与翻页按钮鼠标悬停高亮、锁定简体中文回退链（默认 `17.5 px` 字号）、X11 `Xft.dpi` 缩放以及超长预编辑视口自动滚动防溢出；其余桌面环境自动回退经典 UI。
- **双拼预编辑显示风格切换**：新增 `double_pinyin_preedit_mode` 配置与 Otoha Studio 切换项，默认保持「展开全拼」，可按需切为「紧凑原码」（如 `ve'ui'bu'vg'qt'de`）。
- **双拼显式单引号 `'...'` 中英混输**：支持双拼下通过 `'rust'` 或末尾未闭合 `'tokio` 直接穿插英文并实时预览，同时关闭无引号自动英文抢占，不改变纯双拼输入行为。

### 变更（Changed）
- **Otoha Studio 视觉与动效重构**：采用 WinUI 3 / Fluent 2 分层材质与短时窗不对称动效重构全套页面，并对仪表板与「推理引擎」页完成信息降噪。
- **候选框模式收口**：移除宿主行内预编辑（`clientPreedit`）与竖排候选模式，统一在悬浮候选框顶部展示预编辑编码，减少跨应用光标错位与代码冗余。

### 修复（Fixed）
- **分号双拼与中文标点顶屏边界**：按当前音节位置奇偶精确区分 `;` 作为韵母键与中文分号 `；` 一键顶屏，修复微软/搜狗/智能 ABC 双拼在音节末尾无法顶屏或空串误插编码的问题。
- **X11 闪烁与 Wayland 上屏退场位移**：修复 X11 应用下候选框重绘闪烁遮挡、关闭重开 Fluent 2 插件后失灵以及 Wayland 上屏时退场淡出跳向新光标位置的问题。
- **覆盖安装热生效与社区修复**：修复 `install.sh` 覆盖升级后未自动重启 `otoha-worker.service` 导致继续运行旧版守护进程的问题；合并社区 PR #3（macOS 焦点遮挡、微信预编辑与构建修复）、PR #5（文档口径统一）与 PR #6（Apple Silicon 稳定版编译、Rust 1.97 迭代与 macOS GnuPG 测试路径修复）。

---

## v0.5.0-rc.1（2026-12-17）

结构性架构瘦身重构、新一代 V2 帕累托双模型与 AI Agent + SAE 开放定制生态的首个候选发布版本（Linux Fcitx5 唯一官方维护平台）。

### 新增（Added）
- **纯 Rust Native SIMD 推理核心（`otoha-rt`）与 V2 上下文整句链路**：彻底摆脱 ONNX Runtime（`libonnxruntime.so`）与 OMP v1.0 历史包袱，内置 x86_64（AVX-512 VNNI / AVX2）与 ARM64（NEON `dotprod`）原生算子、`W4A8`/`W8A8` 量化内核、因果上下文编码器与 Fcitx5 环绕文本直连。
- **帕累托最优 V2 双模型定版（OMP v2.0，强制内置基础词库）**：
  - **默认轻快主力 `otoha-v2-flash-1217-w4dec-i8`**：`55.0 MiB`、`88.64%` 综合 P@1、反事实双翻 `75.34%`、R5 3500X 3T 尾键 `2.75 ms` / 单核 1T `4.59 ms`（远低于 144Hz 单帧线）；
  - **高速旗舰 `otoha-v2-pro-1215-w4i8`**：`94 MiB`、`90.05%` 综合 P@1 / `95.39%` 真实前文六域 P@1、3T `8.90 ms` / 4T `7.43 ms` / 单核 1T `16.28 ms`（低于 60Hz 单帧线）。
- **AI Agent + BatchTopK SAE 开放定制生态与稀疏 `JumpReLU` 特征补丁**：
  - 随官方权重同步发布精准对齐的 BatchTopK SAE 特征包（`Apache-2.0`，SafeTensors + `features.jsonl` + `sanity_100.jsonl`）与托管技能 [`skills/otoha-sae-customizer/SKILL.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/skills/otoha-sae-customizer/SKILL.md)；
  - `otoha-rt` 在 6 大因果位点内置可选稀疏 `JumpReLU` 特征补丁钩子（`sae_patch.safetensors`，`10–64 KiB`，单句开销 `< 0.02 ms`，未命中语境严格零扰动，按 `model_id` + `checkpoint_sha256` 单模型严格绑定）；
  - 新增 `otohactl model patch list|import|use|disable|remove` 命令与 Otoha Studio「推理引擎」页内的每模型 SAE 补丁管理器，官网上线 [用 AI Agent + SAE 定制你的模型](/models/sae-customization)。
- **模块化三包标准对齐与统一「推理引擎」页**：
  - [`OMP v2.0`](/spec/omp-v2) 规范、Schema、`otoha-rt` 与 `tools/pack_omp.py` 统一收紧为强制内嵌基础词库 `lexicon.olex`（外部 [`OLP v1.0`](/spec/olp-v1) 覆盖叠加、卸载无缝回退），配套 [`ORP v1.0`](/spec/orp-v1) Rhai 沙箱规则包；
  - Otoha Studio 新增统一「推理引擎」页，一站管理 OMP 模型（支持已退役 V1 模型默认折叠）、每模型绑定的 SAE 补丁、跨模型 OLP 词库与 ORP 规则包。
- **可选本地 OpenPGP 加密诊断语料采集（默认关闭）**：纯本地零网络公钥加密（10 秒倒计时高危确认，全栈零私钥接触）。

### 变更（Changed）
- **8-Crate 拆包与单守护进程架构**：拆出纯推理核心 `otoha-rt`、零网络存储 `otoha-storage` 与全仓唯一隔离联网库 `otoha-updater`；由唯一常驻守护进程 `otoha-runtime` 装配三者并内置 6 小时 `If-None-Match` 后台轮询，**彻底删除 `otoha-update.{service,timer}`、`otohactl serve-stdio` 三跳转发层、`otoha-launch` 与跨进程文件锁**。
- **6-Crate 编译期零网络审计**：CI 与 `tools/check-release-consistency.sh --check-zero-net` 升级为审计全部 6 个零网络 crate（`otoha-rt`、`otoha-session`、`otoha-storage`、`otoha-protocol`、`otoha-ctl`、`otoha-studio`）；Otoha Studio 经 `otoha-protocol` 直连 `otoha-runtime` Unix Socket。
- **平台维护边界收口（Linux Fcitx5 专注维护）**：精简 `ci.yml`、`release.yml` 与 `install.sh`（不再打包 `22 MiB` `libonnxruntime.so`，升级时自动停用并清理旧版 `otoha-update.timer`）；`frontends/windows-weasel/`、`frontends/macos/`、`packaging/windows/` 保留历史源码骨架并标注 `Unmaintained` 供社区认领。

### 破坏性变更（Breaking Changes）
- 运行时不再加载旧版 **OMP v1.0（ONNX）** 模型包；检测到旧 V1 包时将给出清晰的升级指引，旧 V1 模型在官方在线目录中标记为 `deprecated: true` 并默认折叠收纳。

---

## v0.4.2-rc.1（2026-12-05）

历史 `OMP v1.0` 周期的最后一个三端公开发布版本（[GitHub Release](https://github.com/sakura-madoromi/otoha-ime/releases/tag/v0.4.2-rc.1)）。

### 新增（Added）
- **跨发行版便携安装与原子热更新**：新增统一安装脚本 `install.sh`（支持 Arch、Ubuntu/Debian、Fedora、openSUSE 及不可变发行版 `--no-sudo`），替代旧的 AUR / APT / RPM 发行版仓维护模式，并引入原子槽位热更新与自动回滚机制。
- **新版旗舰基础模型 `otoha-20261205h`**：全平台安装包内置模型升级至 7E4D `d=256` + `Conv5` + `ResMix` + 三窗双端 Engram 在策略 DPO 旗舰版（`otoha-20261205h.omp`）。
- **本地纠错驱动习惯学习与严格无痕隐私模式（ZDR）**：新增 `user_learning.db`（`0600` 权限）独立学习库、按应用初始中英文记忆、`Ctrl+Delete` / `Shift+Delete` 原地遗忘与一键物理清除；新增 `otohactl privacy on/off` 与托盘/Studio 无痕模式开关。
- **输入体验增强**：新增软模糊音先验、中英混输、拼写容错、符号与动态短语，以及本地统计分享图导出。

### 变更（Changed）
- **运行时推理加速**：接入模型清单 5 项推荐解码参数（`beam_width = 0` 自动跟随模型推荐）、多架构 SIMD 分发、多束融合投影与零拷贝 KV Cache，单核长句 `P95` 延迟降低 `21%–25%`。
- **单字排序行为收敛**：单字候选固定按词库字频排序，移除历史 `short_lexicon` 配置项。
- **控制面与前端重构**：新增独立控制面 `otohactl` / `otoha-launch`，Otoha Studio 瘦身为经由 `otohactl` 通信的薄壳界面，在 CI 中强化零直接网络依赖审计。

### 修复（Fixed）
- **Windows Weasel 前缀上屏缺陷**：修复选中部分前缀候选时顶部编码行重复拼接原始后缀与尾随 `^` 的问题，并归集 VC++ 2015–2022 应用本地运行库。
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
