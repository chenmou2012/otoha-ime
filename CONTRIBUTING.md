# 参与贡献（Contributing to Otoha）

感谢你关注并参与 **Otoha 音羽输入法**！无论你计划报告问题、改进文档、适配打包，还是提交核心运行时与前端代码，都可以参考本指南快速上手。

参与本仓库的一切交流与协作均需遵守 [行为准则（CODE_OF_CONDUCT.md）](CODE_OF_CONDUCT.md)。

---

## 贡献方式

- **报告缺陷与提交建议**：在提交前请先搜索已有 Issue，避免重复；建议使用 `.github/ISSUE_TEMPLATE/` 中的结构化表单提供复现步骤与环境信息。
- **代码贡献**：修复 `runtime/`、`crates/otoha-protocol/`、`common/`、`fcitx5/`、`rime/` 或 `studio/` 中的缺陷，完善跨平台支持或测试用例。
- **发行与打包维护**：改进 Linux 发行版打包（`packaging/aur/` 或其他发行版脚本）与 Windows 安装流程（`packaging/windows/`）。
- **OMP 模型与词库工具链**：依据 [docs/MODEL_STANDARD.md](docs/MODEL_STANDARD.md) 与 [schema/otoha-model-manifest.schema.json](schema/otoha-model-manifest.schema.json) 完善 `tools/` 打包校验工具或适配新模型包。
- **文档与测试**：补充使用文档、排障指引及边界单元测试。

> 如涉及重大架构调整或新 IPC 协议字段，建议先开 Issue 讨论方案，确认后再编写代码，减少返工。

---

## 开发环境准备

- **Rust 工作区**（`crates/otoha-protocol`、`runtime`、`studio/src-tauri`）：Rust 稳定版工具链（Cargo 2024 edition）与 `clippy`。
- **Otoha Studio 前端**（`studio/`）：Node.js 22+、`pnpm` 12+；Linux 下编译 Tauri 需安装 `webkit2gtk-4.1`、`gtk3`、`libayatana-appindicator`、`librsvg` 等系统开发包。
- **Linux 原生 Fcitx5 插件**（`fcitx5/`）：C++17 编译器、`cmake`、`ninja`、`fcitx5` 开发头文件与 `nlohmann-json`。
- **Windows 安装包与 Rime 前端**（`rime/`、`packaging/windows/`）：Visual Studio 2022 Build Tools（含 C++ ATL）、Inno Setup 6，详见 [rime/README-windows.md](rime/README-windows.md)。

---

## 架构红线与代码规范

本仓库与上游模型训练仓库彻底物理分离，仅以 **OMP v1.0** 作为契约。提交代码前请务必确认遵守以下约束（与 [AGENTS.md](AGENTS.md) 保持一致）：

1. **平台无关内核与显式 OS 边界**
   - `runtime/src/engine/` 与 `runtime/src/package/` 内核层**禁止出现** `#[cfg(unix)]`、`#[cfg(windows)]` 或 `#[cfg(target_os = ...)]` 条件编译。
   - 操作系统特定调用仅允许收敛于以下 5 个边界文件：
     - `crates/otoha-protocol/src/client.rs`
     - `runtime/src/ipc/{mod,unix,windows}.rs`
     - `runtime/src/storage/mod.rs`
     - `runtime/src/daemon/diagnostics.rs`
     - `runtime/src/main.rs`
2. **协议与公共代码单一事实来源**
   - Rust 侧 IPC 消息、配置/双拼/短语 DTO 与超时客户端统一维护在 `crates/otoha-protocol/`，不在 `runtime/` 与 `studio/` 间复制结构体定义。
   - C++ 前端公共 IPC 客户端、`LiveConfig` 与 UTF-8 工具统一维护在 `common/`（`otoha_common`），供 `fcitx5/` 与 `rime/` 共用。
3. **零外部私有路径硬编码**
   - 脚本、测试与打包逻辑不得硬编码私有开发目录（如 `outputs/`、`.venv/` 等）；模型包或 ONNX Runtime 动态库一律通过 CLI 参数或环境变量（如 `OTOHA_TEST_OMP_MODEL`、`ORT_DYLIB_PATH`）传入。
4. **Windows 打包脚本保留 UTF-8 BOM**
   - `packaging/windows/build-installer.ps1`、`packaging/windows/build-weasel-otoha.ps1` 与 `packaging/windows/otoha-setup.iss` 必须保留文件头 UTF-8 BOM（`\xef\xbb\xbf`），防止英文版 Windows 下 PowerShell 5.1 与 Inno Setup 6 解析中文失败。
5. **零明文隐私底线**
   - 任何模块（含日志、诊断输出、SQLite 统计库与前端状态）均不得落盘用户输入的汉字、拼音串或原始按键字符。
6. **简体中文注释与无性能宣称原则**
   - 新增与修改的源码注释统一使用清晰、直白的**简体中文**，仅保留通用标准技术术语与代码标识符（如 `ONNX`、`Beam-5`、`KV Cache`、`SQLite WAL`）。
   - 注释只说明设计意图、数据结构与边界条件，**不在源码注释中写入性能数字宣称**（如“亚微秒级”“`< 50 μs`”等）。

---

## 提交前本地检查

请根据改动范围运行对应检查，确保与 [`.github/workflows/ci.yml`](.github/workflows/ci.yml) 中的四项 CI 门禁一致：

```bash
# 1. Rust 运行时、协议库测试与 Clippy 静态检查
cargo test --locked -p otoha-protocol -p otoha-runtime
cargo clippy --locked --all-targets -p otoha-protocol -p otoha-runtime

# 2. Otoha Studio 前端构建与 Tauri Rust 测试
(cd studio && pnpm install --frozen-lockfile && pnpm build)
cargo test --locked -p otoha-studio

# 3. Linux 原生 fcitx5-otoha 插件编译与无头集成测试
cmake -S fcitx5 -B fcitx5/build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=ON
cmake --build fcitx5/build
ctest --test-dir fcitx5/build --output-on-failure

# 4. 如改动了 Windows 打包脚本，校验 UTF-8 BOM 未丢失
python3 -c '
for p in [
    "packaging/windows/build-installer.ps1",
    "packaging/windows/build-weasel-otoha.ps1",
    "packaging/windows/otoha-setup.iss",
]:
    with open(p, "rb") as f:
        assert f.read(3) == b"\xef\xbb\xbf", f"缺少 UTF-8 BOM: {p}"
print("Windows 脚本 UTF-8 BOM 检查通过")
'
```

---

## Commit 与 Pull Request 规范

- **提交信息**：推荐使用 [Conventional Commits](https://www.conventionalcommits.org/zh-hans/) 风格，例如：
  - `feat(runtime): 支持自定义双拼键位导出`
  - `fix(fcitx5): 修复候选翻页越界时的状态重置`
  - `docs: 补充 Arch Linux 容器验证说明`
- **PR 粒度**：每个 PR 尽量聚焦单一问题或单一特性；若修改用户可见行为或配置字段，请同步更新对应文档与测试。
- **PR 描述**：请按 [`.github/PULL_REQUEST_TEMPLATE.md`](.github/PULL_REQUEST_TEMPLATE.md) 如实填写改动说明、本地验证命令及合规勾选清单。

---

## 贡献许可说明（Inbound = Outbound）

本项目不要求签署额外的个人/企业 CLA。你向本仓库提交 Pull Request 或补丁，即表示你有权提交该贡献，并同意按对应模块既定的开源许可证对外发布：

- **输入法产品与工具链代码**（`runtime/`、`crates/`、`common/`、`fcitx5/`、`rime/module.cpp`、`studio/`、`tools/`、`packaging/`、`docs/`、`schema/`）：遵循 **`GPL-3.0-or-later`**（见 [`LICENSE`](LICENSE)）。
- **历史 Rime 桥接补丁**（`rime/bridge.{h,cpp}`、`rime/upstream.patch`）：遵循 **`LGPL-2.1-or-later`**。
- **神经网络模型权重贡献**（如有上游或独立权重分发）：遵循 **`Apache-2.0`**（见 [`packaging/licenses/LICENSE-APACHE-2.0.txt`](packaging/licenses/LICENSE-APACHE-2.0.txt)）；衍生自 `rime-ice` 的经典词库产物遵循 **`GPL-3.0-or-later`**。

完整模块许可矩阵与第三方归属见 [NOTICE](NOTICE)。
