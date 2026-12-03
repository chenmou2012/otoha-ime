# 参与贡献

欢迎反馈问题、补充文档、维护发行版打包或提交代码。所有协作均遵守 [行为准则（CODE_OF_CONDUCT.md）](CODE_OF_CONDUCT.md)。

## 可以参与的方向

- 提交问题或建议前请先搜索已有 Issue，避免重复；建议使用 `.github/ISSUE_TEMPLATE/` 里的表单附上复现步骤和环境信息。
- 代码改动可覆盖 `runtime/`、`crates/otoha-protocol/`、`common/`、`fcitx5/`、`rime/`、`macos/` 和 `studio/`，包括缺陷修复、跨平台适配与单元测试。
- 打包维护包括 Arch Linux AUR（`packaging/aur/`）、其他 Linux 发行版构建脚本（`packaging/repos/`）、Windows 安装包（`packaging/windows/`）以及 macOS 安装包与 Cask 模板（`packaging/macos/`）。
- 模型与词库工具链位于 `tools/`，需符合 [docs/MODEL_STANDARD.md](docs/MODEL_STANDARD.md) 与 [schema/otoha-model-manifest.schema.json](schema/otoha-model-manifest.schema.json)。

如果涉及较大的结构改动或新增 IPC 协议字段，建议先开 Issue 讨论方案再动手写代码。

## 开发环境

- Rust 工作区（`crates/otoha-protocol`、`runtime`、`studio/src-tauri`）：Rust 稳定版工具链（Cargo 2024 edition）和 `clippy`。
- Otoha Studio 前端（`studio/`）：Node.js 22+、`pnpm` 12+；Linux 下编译 Tauri 还需要 `webkit2gtk-4.1`、`gtk3`、`libayatana-appindicator`、`librsvg` 开发包。
- Linux 原生 Fcitx5 插件（`fcitx5/`）：C++17 编译器、`cmake`、`ninja`、`fcitx5` 开发头文件与 `nlohmann-json`。
- Windows 安装包与 Rime 前端（`rime/`、`packaging/windows/`）：Visual Studio 2022 Build Tools（含 C++ ATL）和 Inno Setup 6，详见 [rime/README-windows.md](rime/README-windows.md)。
- macOS 原生 InputMethodKit 前端与安装包（`macos/`、`packaging/macos/`）：macOS 14+ 与 Xcode Command Line Tools（提供 `swiftc`、`codesign`、`pkgbuild`、`vtool`），详见 [macos/README.md](macos/README.md)。

## 代码约定与边界

本仓库与模型训练仓库分离，两仓只通过 OMP v1.0 规范衔接。提交代码前请确认符合以下约定（与 [AGENTS.md](AGENTS.md) 一致）：

1. 平台无关内核与显式 OS 边界
   - `runtime/src/engine/` 和 `runtime/src/package/` 内核层不写 `#[cfg(unix)]`、`#[cfg(windows)]` 或 `#[cfg(target_os = ...)]` 条件编译。
   - 操作系统相关调用收敛在 5 个文件内：
     - `crates/otoha-protocol/src/client.rs`
     - `runtime/src/ipc/{mod,unix,windows}.rs`
     - `runtime/src/storage/mod.rs`
     - `runtime/src/daemon/diagnostics.rs`
     - `runtime/src/main.rs`
2. 协议与公共代码单一来源
   - Rust 侧 IPC 消息、配置/双拼/短语结构与客户端统一维护在 `crates/otoha-protocol/`，不在 `runtime/` 与 `studio/` 间复制定义。
   - C++ 前端公共 IPC 客户端、`LiveConfig` 和 UTF-8 工具统一维护在 `common/`（`otoha_common`），供 `fcitx5/` 与 `rime/` 共用。
3. 不硬编码本机私有路径
   - 脚本、测试和打包逻辑不能写死私有目录（如 `outputs/`、`.venv/`）；模型包或 ONNX Runtime 动态库一律通过命令行参数或环境变量（如 `OTOHA_TEST_OMP_MODEL`、`ORT_DYLIB_PATH`）传入。
4. Windows 脚本保留 UTF-8 BOM
   - `packaging/windows/build-installer.ps1`、`packaging/windows/build-weasel-otoha.ps1`、`packaging/windows/otoha-setup.iss` 与 `packaging/windows/uninstall.ps1` 必须保留文件头 UTF-8 BOM（`\xef\xbb\xbf`），避免英文版 Windows 下 PowerShell 5.1 与 Inno Setup 6 乱码。
5. 不落盘用户输入明文
   - 日志、诊断输出、SQLite 统计库与前端状态均不得写入用户输入的汉字、拼音串或原始按键字符。
6. 简体中文注释，不写性能口号
   - 新增与修改的源码注释统一使用简体中文，说明设计意图、数据结构和边界条件，不在注释里写性能数字宣称。

## 提交前本地检查

按改动范围运行对应检查，与 [`.github/workflows/ci.yml`](.github/workflows/ci.yml) 中的 CI 任务保持一致：

```bash
# 1. Rust 运行时、协议库测试与 Clippy
cargo test --locked -p otoha-protocol -p otoha-runtime
cargo clippy --locked --all-targets -p otoha-protocol -p otoha-runtime

# 2. Otoha Studio 前端构建与 Tauri Rust 测试
(cd studio && pnpm install --frozen-lockfile && pnpm build)
cargo test --locked -p otoha-studio

# 3. Linux 原生 fcitx5-otoha 插件编译与无头测试
cmake -S fcitx5 -B fcitx5/build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=ON
cmake --build fcitx5/build
ctest --test-dir fcitx5/build --output-on-failure

# 4. macOS 原生 InputMethodKit 前端构建与 IPC 冒烟测试（macOS 上运行）
bash macos/build.sh
SDK_PATH="$(xcrun --show-sdk-path)"
swiftc -swift-version 5 -target "$(uname -m)-apple-macos14.0" -sdk "$SDK_PATH" \
  macos/Sources/OtohaTypes.swift macos/Sources/OtohaIPC.swift macos/Tests/ipc_smoke_test.swift \
  -o /tmp/otoha-macos-ipc-smoke
/tmp/otoha-macos-ipc-smoke "$PWD/macos/build/Otoha.app/Contents/MacOS/otoha-runtime"

# 5. 改动 Windows 打包脚本后，校验 UTF-8 BOM 未丢失
python3 -c '
for p in [
    "packaging/windows/build-installer.ps1",
    "packaging/windows/build-weasel-otoha.ps1",
    "packaging/windows/otoha-setup.iss",
    "packaging/windows/uninstall.ps1",
]:
    with open(p, "rb") as f:
        assert f.read(3) == b"\xef\xbb\xbf", f"缺少 UTF-8 BOM: {p}"
print("Windows 脚本 UTF-8 BOM 检查通过")
'
```

## Commit 与 Pull Request

提交信息推荐使用 [Conventional Commits](https://www.conventionalcommits.org/zh-hans/)，例如 `feat(runtime): 支持自定义双拼键位导出`、`fix(fcitx5): 修复候选翻页越界时的状态重置` 或 `docs: 补充 Arch Linux 容器验证说明`。

每个 PR 尽量聚焦一个问题或一项改动；修改用户可见行为或配置字段时，请一并更新文档与测试，并按 [`.github/PULL_REQUEST_TEMPLATE.md`](.github/PULL_REQUEST_TEMPLATE.md) 填写说明和本地验证命令。

## 贡献许可（Inbound = Outbound）

本项目不需要签署 CLA。提交 Pull Request 或补丁即表示你有权提交该改动，并同意按所在模块现有许可证发布：

- 输入法产品与工具链代码（`runtime/`、`crates/`、`common/`、`fcitx5/`、`macos/`、`rime/module.cpp`、`studio/`、`tools/`、`packaging/`、`docs/`、`schema/`）：`GPL-3.0-or-later`（见 [`LICENSE`](LICENSE)）。
- 历史 Rime 桥接补丁（`rime/bridge.{h,cpp}`、`rime/upstream.patch`）：`LGPL-2.1-or-later`。
- 神经网络模型权重贡献：`Apache-2.0`（见 [`packaging/licenses/LICENSE-APACHE-2.0.txt`](packaging/licenses/LICENSE-APACHE-2.0.txt)）；衍生自 `rime-ice` 的经典词库遵循 `GPL-3.0-or-later`。

完整许可矩阵与第三方归属见 [NOTICE](NOTICE)。
