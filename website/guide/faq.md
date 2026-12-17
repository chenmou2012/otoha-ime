---
title: 常见问题与排障
description: 解答安装后启用、Fcitx5 插件检测、Electron/QQ 前文边界、与小狼毫共存、SmartScreen 提示及模型回滚等常见问题。
---

# 常见问题与排障

## Linux 装完后在 Fcitx5 里找不到「Otoha（音羽）」

按顺序排查四项：

1. 确认系统已安装 Fcitx5 `5.1` 及以上版本（`fcitx5 --version`）。
2. 重载输入法框架让其扫描新插件：X11 下执行 `fcitx5 -r -d`；KDE Wayland 下在系统设置「虚拟键盘」重新选中 Fcitx5 或注销重登。
3. 若安装时使用了 `--no-sudo`，需要注销并重新登录一次桌面会话，让 `~/.config/environment.d/60-otoha-fcitx5.conf` 生效。
4. 运行一站式体检确认守护进程与服务状态：

```bash
otohactl status
otohactl doctor
```

## 打字时没有中文候选，或提示未加载模型

当前官方安装包与 Linux 一键脚本均默认预装基础 `.omp` 模型。如果你使用的是精简/纯离线环境或手动清空过模型目录，只需通过以下任一入口重新激活模型，无需重启输入法：

- 在 **Otoha Studio → 推理引擎** 点击「下载并启用」推荐模型，或点击「导入本地 `.omp` 模型文件」；
- 在终端运行：

```bash
otohactl model import path/to/model.omp --switch
```

## 为什么在某些聊天软件（如 QQ / Electron 应用）里上下文消歧偶尔不准

部分客户端（尤其是部分 Electron / 自定义输入框）不向输入法框架暴露光标左侧的 `SurroundingText`。在这些应用里，Otoha 只能依赖本地会话环形缓冲（`otoha-session`）维护你刚刚打过的历史句。

如果你在两个不同话题的聊天窗口之间快速切换，或者用鼠标点选修改了中间旧文字，本地缓冲可能残留上一句的旧语境。遇到明显偏题时：

- 按 `Esc` 取消当前预编辑或停顿后继续输入，状态机在连续两次未采纳首选后会自动触发安全阀回落到零上下文；
- 对不希望保留任何前文或习惯的窗口，可临时执行 `otohactl privacy on` 开启严格隐私模式（ZDR）。

## 如何回滚到旧模型，或防止自动更新覆盖掉自己选的轻量模型

- **回滚**：如果刚发生过模型自动更新，在 **Otoha Studio → 推理引擎** 顶部点击「回滚至上一模型」，或在终端运行 `otohactl model rollback`。
- **防覆盖钉选**：当你手动切换到任意非官方默认模型（例如从高精度版切到 30 MiB 极速 W4 档）时，系统会自动标记为手动钉选，后台检测不会再覆盖你的选择；想重新跟随官方首选时取消钉选或执行 `otohactl model unpin`。

## 低内存设备或笔记本省电场景选哪个模型

优先选择默认轻快主力 **`Otoha V2 Flash 1217 W4Dec+I8`**（完整 `.omp` 约 `55.0 MiB`、峰值内存 `110.6 MiB`、R5 3500X 3T 尾键 `2.75 ms` / 1T `4.59 ms`）；内存充裕且追求极限精度可选旗舰 **`Otoha V2 Pro 1215 W4+I8`**（约 `94 MiB`、综合 `90.05%` / 真实前文 `95.39%`）。详见 [官方模型卡](/models/catalog)。

## 关闭 Otoha Studio 窗口后还能正常打字和自动更新吗

可以。输入法前端直接连接后台单守护进程 `otoha-runtime`，后台更新轮询（6 小时 `If-None-Match`）已内置于守护进程中的 `otoha-updater` 模块，无需 `otoha-update.timer` 也无需常驻图形界面。关闭 Studio 窗口默认直接退出进程释放 WebView 内存，不影响打字也不影响定时检测；需要常驻托盘时可在「手感与隐私」中开启。

## Windows 安装 Otoha 会影响已有的官方小狼毫吗

不会。Windows 版 Otoha 使用 5 组独立 TSF COM GUID、独立服务 `OtohaWeaselServer.exe`、独立命名管道、独立注册表根键 `Software\Otoha\Weasel` 和独立目录 `%APPDATA%\OtohaRime`。安装、升级或卸载均不触碰官方小狼毫。

## Windows 下载安装包时出现 SmartScreen 拦截

开源项目目前未购置商业 EV 代码签名证书，Windows Defender SmartScreen 对新发布的 `.exe` 通常会弹出未知发布者提示。先按 [独立核验 SHA-256 与 GPG 签名](/security/verification) 核对文件哈希与 [下载中心](/download) 一致，确认无误后再点「更多信息 → 仍要运行」。
