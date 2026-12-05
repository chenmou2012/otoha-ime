---
title: Windows（Tier 2）安装与卸载
description: 在 Windows 10/11（Tier 2 次级支持）上安装 Otoha 音羽输入法、与官方小狼毫隔离共存、升级与卸载。
---

# Windows（Tier 2）安装与卸载

::: warning Tier 2 次级支持说明
Windows 当前属于 **Tier 2 次级支持平台**：不保证在所有系统和高 DPI 环境下开箱即用，但基础链路完整，遇到问题通常经过少量排查或修复即可正常使用。如果你熟悉 Windows TSF、C++、Weasel 或 Inno Setup，欢迎前往 [平台支持分级与维护者招募](/guide/platform-support#windows-tier-2) 认领维护。
:::

Windows 版基于独立编译的 Rime + Weasel 前端，全部 COM 标识、服务名、命名管道、注册表键和用户目录均与官方小狼毫隔离，可以同时安装且互不干扰。

## 1. 下载与安装

1. 前往 [下载中心（Windows 面板）](/download#windows) 获取最新 64 位安装包（提供 Cloudflare R2 与 GitHub Releases 双镜像）。
2. 如果 Windows Defender SmartScreen 提示未知发布者，先按 [独立核验 SHA-256 与 GPG 签名](/security/verification) 核对文件哈希，确认一致后再点击「更多信息 → 仍要运行」。
3. 双击向导并确认 UAC 提示，安装程序会部署四组组件：
   - 独立 TSF 前端（系统输入法列表中显示为 `Otoha 音羽输入法 (Rime + Weasel)`）；
   - 本地推理守护进程 `otoha-runtime.exe` 与内置基础 `.omp` 模型；
   - 控制面 `otohactl.exe`、无黑窗启动器 `otoha-launch.exe` 及计划任务 `\OtohaUpdater`（每 6 小时唤醒一次，仅在用户授权联网后发请求）；
   - 按需启动的控制面板 `otoha-studio.exe` 及开始菜单快捷方式（默认不勾选开机驻留托盘）。
4. 安装结束后按 `Win + Space` 切换到 **Otoha 音羽输入法** 即可打字。如需切换其他模型、词库或规则包，打开 **Otoha Studio → 模型管理**。

## 2. 与官方小狼毫隔离共存

电脑上已安装官方小狼毫（如雾凇、万象方案）时，无需卸载或修改原有配置。两者在 7 个维度完全隔离：

<details>
<summary>查看 7 项隔离明细（GUID / 服务名 / 注册表 / 目录）</summary>

| 隔离项 | 官方小狼毫（Weasel） | Otoha 音羽输入法 |
| :--- | :--- | :--- |
| 系统输入法名称 | `小狼毫` / `Weasel` | `Otoha 音羽输入法 (Rime + Weasel)` |
| TSF COM CLSID 与 Profile GUID | 上游默认 GUID | 5 组独立 UUID |
| TSF 动态库 | `weasel.dll` / `weaselx64.dll` | `otoha_weasel.dll` / `otoha_weaselx64.dll` |
| 服务与部署程序 | `WeaselServer.exe` / `WeaselDeployer.exe` | `OtohaWeaselServer.exe` / `OtohaWeaselDeployer.exe` |
| IPC 窗口与命名管道 | `WeaselIPCWindow_1.0` / `WeaselNamedPipe` | `OtohaWeaselIPCWindow_1.0` / `OtohaWeaselNamedPipe` |
| 注册表根键（HKLM / HKCU） | `Software\Rime\Weasel` | `Software\Otoha\Weasel` |
| 用户数据与日志目录 | `%APPDATA%\Rime` | `%APPDATA%\OtohaRime` |

</details>

## 3. 版本升级

在 **Otoha Studio → 更新与公告** 开启联网检测后，计划任务会定期调用 `otohactl.exe update tick`。点击「立即安装更新」前，`otohactl.exe` 会先校验目录签名与安装包 SHA-256，校验通过后触发一次 UAC 确认并覆盖安装，保留已有模型、自定义短语和个人设置。也可以直接从 [下载中心](/download#windows) 下载新版安装包覆盖安装。

## 4. 卸载

卸载程序会依次注销计划任务、停止 `OtohaWeaselServer.exe` / `otoha-studio.exe` / `otohactl.exe` / `otoha-runtime.exe`、注销 Otoha TSF 输入法并清理 `Software\Otoha` 注册表项，不会改动官方小狼毫。

可通过以下任意一种入口卸载：

1. **Windows 系统设置**：在「设置 → 应用 → 已安装的应用」或控制面板中卸载 **Otoha 音羽输入法**。
2. **Otoha Studio**：在「更新与公告」页面底部展开高级选项，点击卸载入口。
3. **PowerShell 脚本**：直接运行安装目录附带的 `uninstall.ps1`：

```powershell
# 仅卸载程序（保留用户配置与已下载的 .omp 模型）
powershell -ExecutionPolicy Bypass -File "$env:ProgramFiles\Otoha\bin\uninstall.ps1"

# 卸载程序并同时删除用户配置与模型缓存
powershell -ExecutionPolicy Bypass -File "$env:ProgramFiles\Otoha\bin\uninstall.ps1" -PurgeUserData
```
