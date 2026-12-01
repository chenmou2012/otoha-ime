# Otoha 音羽输入法（`otoha-ime`）

端侧本地神经网络中文整句拼音输入法客户端、推理运行时、桌面控制面板与跨平台发行打包仓库。

## 架构概览

- **`ime/runtime/`**：纯 Rust 本地推理与编排守护进程 `otoha-runtime`（ONNX Runtime C API `ABI >= 24` 动态发现、内置 `OLEX v1` 常驻内存词库、全拼 + 7 套主流双拼 + 自定义双拼 + 11 组模糊音、原生实用工具与自定义短语、无模型待机态与热切换、SQLite WAL 零明文数值统计）。
- **`ime/fcitx5/`**：Linux 原生直连 Fcitx5 5.1+ 插件 `fcitx5-otoha`（C++20，仅链接公开 `Fcitx5::Core`，零 `librime` 依赖，与官方 `fcitx5-rime` 零冲突共存）。
- **`ime/rime/`**：跨平台极薄 `librime-otoha` 插件与零雾凇独立方案 `otoha.schema.yaml`（供 Windows 独立版 Weasel 及 Rime 生态复用）。
- **`ime/studio/`**：Vue 3 + Tauri 2 跨平台系统托盘与控制面板 `Otoha Studio`（模型导入与热切、双拼交互键位图谱、模糊音矩阵、诊断探针与可自定义脱敏统计仪表板）。
- **`ime/tools/`**：`OLEX v1` 离线词库编译器 `build_lexicon.py`。
- **`ime/packaging/`**：
  - `aur/`：Arch Linux AUR 一源四包（`otoha-runtime` / `otoha-studio` / `fcitx5-otoha` / `otoha`）与独立 `Apache-2.0` 权重包 `otoha-model-pro`，含干净 Docker 验包脚本。
  - `windows/`：**「Otoha 音羽输入法 (over Rime + Weasel)」** 零冲突独立安装包构建脚本（基于上游 `rime/weasel 0.17.4` 12 处命名空间隔离补丁 + Inno Setup 6 安装向导，与官方小狼毫 100% 共存）。
  - `pack-model.sh`：独立神经模型权重归档打包工具。

## 开源许可证与致谢

- 程序源代码与 `OLEX v1` 词库产物遵循 **`GPL-3.0-or-later`**（见 [`LICENSE`](./LICENSE)）。
- 独立分发的神经网络模型权重包遵循 **`Apache-2.0`**（安装包不内嵌模型权重，可独立下载或在 Otoha Studio 本地导入）。
- 完整模块许可证矩阵及对 `Rime`、`Weasel`（小狼毫）、`Fcitx 5`、`rime-ice`、`OpenCC`、`ONNX Runtime` 等上游开源项目的致谢见 [`NOTICE`](./NOTICE)。
