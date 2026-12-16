# Windows 10/11 构建与一键安装包指南（Otoha 音羽输入法 over Rime + Weasel）

Windows 版采用 **独立零冲突定制版 Rime + Weasel 0.17.4** 架构，完整保留对上游 **Rime**（`BSD-3-Clause`）与 **Weasel（小狼毫）**（`GPL-3.0`）的开源致谢，同时彻底隔离以下标识，**与用户已安装的官方小狼毫 100% 零冲突共存**：

| 隔离维度 | 官方小狼毫（Weasel） | Otoha 音羽输入法 (over Rime + Weasel) |
| :--- | :--- | :--- |
| 系统输入法列表显示名 | `小狼毫` / `Weasel` | `Otoha 音羽输入法 (Rime + Weasel)` / `Otoha IME (Rime + Weasel)` |
| TSF COM CLSID & Profile GUID | `{A3F4CDED-...}` / `{3D02CAB6-...}` | `{7E8C4A12-...}` / `{4A91D203-...}`（5 组独立 UUID） |
| TSF DLL 文件名 | `weasel.dll` / `weaselx64.dll` | `otoha_weasel.dll` / `otoha_weaselx64.dll` |
| 服务与部署程序 | `WeaselServer.exe` / `WeaselDeployer.exe` / `WeaselSetup.exe` | `OtohaWeaselServer.exe` / `OtohaWeaselDeployer.exe` / `OtohaWeaselSetup.exe` |
| IPC 窗口与命名管道 | `WeaselIPCWindow_1.0` / `WeaselNamedPipe` | `OtohaWeaselIPCWindow_1.0` / `OtohaWeaselNamedPipe` |
| 注册表根键（HKLM & HKCU） | `Software\Rime\Weasel` | `Software\Otoha\Weasel` |
| 用户数据与日志目录 | `%APPDATA%\Rime` / `%TEMP%\rime.weasel` | `%APPDATA%\OtohaRime` / `%TEMP%\otoha.weasel` |

## 架构概览

```text
Otoha 音羽输入法 (over Rime + Weasel TSF 前端)
  └─ rime.dll (静态编入 frontends/windows-weasel/ 与 frontends/common/)
       │  热路径直连 Named Pipe (Overlapped + SID/DACL): \\.\pipe\otoha-worker-<当前用户SID>
       ▼  （管道离线时非阻塞委托 otohactl.exe service ensure 拉起，与 Studio 生命周期解耦）
otoha-runtime.exe (常驻本地推理 + OLEX v1 词库 + 主配置落盘 + 无模型待机模式 + 零明文统计)
       ▲  Windows Named Pipe: \\.\pipe\otoha-worker-<当前用户SID>
       │
otohactl.exe + otoha-launch.exe (必装统一控制面、Windows 计划任务 \OtohaRuntime / \OtohaUpdater 与唯一联网验签二进制)
       ▲  子进程 --json / --json-stream 透传
       │
otoha-studio.exe (按需启动的 Tauri 2 图形薄壳，零直接网络依赖，可选托盘驻留)
```

> 自 `0.4.0` 起，Otoha 采用 **OMP v1.0 自包含模型包（`.omp`，`tar + zstd`）**。当前 Windows 自包含安装包默认已内置通过 SHA-256 校验的基础 `.omp` 模型包（预解包至 `{app}\models\<model_id>\`，如 `otoha-20261205h`，内含神经权重与 OLEX v1 经典词库）及 `onnxruntime.dll`，离线装完即可直接打字；安装后默认会在后台触发一次 `otohactl update tick` 检查并热更新最新签名模型（向导中取消勾选可保持纯离线）。如需手动导入或切换其他 `.omp` 模型包，可在 **Otoha Studio → 模型管理** 直接操作，无需重启。

## 在 Windows 10/11 构建一键安装包

### 前置依赖

1. **Visual Studio 2022（或 2019）Build Tools**：勾选「使用 C++ 的桌面开发」、**C++ ATL（x86/x64）** 与 Windows 10/11 SDK；
2. **Rust（MSVC 工具链）**、`Node.js 22+`、`pnpm`、`Git`、`CMake`；
3. **Inno Setup 6**：`winget install JRSoftware.InnoSetup`。

### 一键构建命令

在仓库根目录直接执行（无需准备独立词库文件）：

```powershell
powershell -ExecutionPolicy Bypass -File packaging\windows\build-installer.ps1
```

构建完成后产出：
- `packaging\dist\Otoha-Setup-0.4.2-rc.1-x64.exe`
- `packaging\dist\Otoha-Setup-0.4.2-rc.1-x64.sha256`

### 仅迭代编译运行时与控制面板（复用已编译 Weasel 产物）

首次编译 Boost + librime + Weasel 完成后，后续改动 Rust 或 Vue 代码可跳过 Weasel 重编：

```powershell
powershell -ExecutionPolicy Bypass -File packaging\windows\build-installer.ps1 -SkipWeaselBuild
```

### 更换安装包默认内置的基础模型

运行 `python3 tools/pack_omp.py --source <模型目录> --lexicon <词库路径.olex> --output-dir packaging/dist` 生成 `<model_id>.omp` 与 `.omp.sha256`，上传至 Cloudflare R2 与 GitHub Releases 后，同步更新 `packaging/default-model.json` 与 [`packaging/windows/otoha-setup.iss`](../../packaging/windows/otoha-setup.iss) 顶部的 `DefaultModelId` 重新打包即可。
