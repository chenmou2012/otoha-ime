---
title: Windows 安装与卸载
description: Windows 10/11 安装 Otoha 音羽输入法、与官方小狼毫隔离共存说明、在线升级与卸载方式。
---

# Windows 安装与卸载

Windows 版基于独立编译的 Rime + Weasel 0.17.4 前端，所有 COM 标识、服务名、命名管道、注册表路径和用户目录均与官方小狼毫分开，可以同时安装。

## 1. 下载与安装

1. 在 [下载中心](/download) 下载自包含安装包 `Otoha-Setup-0.4.2-rc.1-x64.exe`（默认优先提供 Cloudflare R2 镜像，也提供 GitHub Releases 备用链接）。
2. 双击运行安装向导，并在系统弹出 UAC 提示时点击确认。如果 Windows Defender SmartScreen 提示未知发布者，建议先按 [独立核验 SHA-256 与 GPG 签名](/security/verification) 核对哈希，确认一致后再选择「更多信息 -> 仍要运行」。
3. 安装程序会部署四部分组件：
   - 独立 TSF 输入法前端（系统输入法列表中显示为 `Otoha 音羽输入法 (Rime + Weasel)`）
   - 本地推理守护进程 `otoha-runtime.exe`、随附的 `onnxruntime.dll` 与内置只读基础 `.omp` 模型包（预解包至 `{app}\models\`，离线装完即可打字）
   - 统一控制面 `otohactl.exe`、无黑窗启动器 `otoha-launch.exe` 以及用于周期性更新检测的 Windows 计划任务（`\OtohaUpdater`，每 6 小时唤醒一次，仅在用户同意联网后才会发起请求）
   - 按需启动的图形控制面板 `otoha-studio.exe` 及开始菜单快捷方式（安装向导中默认不勾选开机驻留托盘，可按需勾选或在 Studio 偏好设置中切换）
4. 安装完成后，按 `Win + Space` 切换到 **Otoha 音羽输入法**即可直接打字；后台默认会检查并热更新最新签名模型。如需手动切换或离线导入其他 `.omp` 模型，可打开 **Otoha Studio -> 模型管理**（或在终端使用 `otohactl model install` / `otohactl model import`）。

## 2. 与官方小狼毫共存

如果电脑上已经配置了官方小狼毫（如雾凇、万象方案），不需要卸载或改动现有配置。两套输入法的运行目录和注册表键互相隔离。

<details>
<summary>查看 7 项隔离明细（GUID / 服务名 / 注册表 / 目录）</summary>

| 隔离项 | 官方小狼毫（Weasel） | Otoha 音羽输入法 |
| :--- | :--- | :--- |
| 系统输入法名称 | `小狼毫` / `Weasel` | `Otoha 音羽输入法 (Rime + Weasel)` |
| TSF COM CLSID 与 Profile GUID | 上游默认 GUID | 5 组独立 UUID |
| TSF 动态库文件名 | `weasel.dll` / `weaselx64.dll` | `otoha_weasel.dll` / `otoha_weaselx64.dll` |
| 服务与部署可执行文件 | `WeaselServer.exe` / `WeaselDeployer.exe` | `OtohaWeaselServer.exe` / `OtohaWeaselDeployer.exe` |
| IPC 窗口与命名管道 | `WeaselIPCWindow_1.0` / `WeaselNamedPipe` | `OtohaWeaselIPCWindow_1.0` / `OtohaWeaselNamedPipe` |
| 注册表根键（HKLM / HKCU） | `Software\Rime\Weasel` | `Software\Otoha\Weasel` |
| 用户数据与日志目录 | `%APPDATA%\Rime` | `%APPDATA%\OtohaRime` |

</details>

## 3. 版本升级

在 **Otoha Studio -> 更新与公告** 中开启联网检测后，由后台计划任务调用 `otohactl.exe update tick` 定期检测新版本。点击「立即安装更新」前，`otohactl.exe` 会先校验目录签名与安装包 SHA-256，校验通过后触发一次 UAC 确认并覆盖安装。升级过程会保留已下载的模型、用户短语和个人设置。

也可以直接去 [下载中心](/download) 下载新版安装包覆盖安装。

## 4. 卸载

卸载程序会先注销后台计划任务，依次停止 `OtohaWeaselServer.exe`、`otoha-studio.exe`、`otohactl.exe` 和 `otoha-runtime.exe`，注销 Otoha 的 TSF 输入法并清理 `Software\Otoha` 注册表项，不会改动官方小狼毫或其他输入法。有以下三种入口：

1. Windows 系统设置：在「设置 -> 应用 -> 已安装的应用」或「控制面板 -> 卸载程序」中找到 **Otoha 音羽输入法** 卸载。
2. Otoha Studio：在 **更新与公告** 页面底部展开高级选项，点击卸载入口拉起卸载向导。
3. PowerShell 脚本：安装目录内附带 `uninstall.ps1`，加上 `-PurgeUserData` 可同时清理用户配置与已下载的 `.omp` 模型：

```powershell
# 仅卸载程序（保留用户配置与已下载的 .omp 模型）
powershell -ExecutionPolicy Bypass -File "$env:ProgramFiles\Otoha\bin\uninstall.ps1"

# 卸载程序并删除用户配置与模型缓存
powershell -ExecutionPolicy Bypass -File "$env:ProgramFiles\Otoha\bin\uninstall.ps1" -PurgeUserData
```
