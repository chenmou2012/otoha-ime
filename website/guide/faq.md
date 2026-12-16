---
title: 常见问题与排障
description: 安装后无模型待机、与小狼毫共存、SmartScreen 提示、Fcitx5 插件检测与模型回滚等常见问题解答。
---

# 常见问题与排障

## 安装完成后打字没有中文候选

当前 Windows 自包含安装包与 Linux / macOS 统一安装脚本均已内置基础模型包，装完即可直接打字。如果你是通过不含模型权重的发行版软件包或源码构建安装的，首次启动时 `otoha-runtime` 会处于无模型待机状态，此时打开 **Otoha Studio -> 模型管理**：

- 在「官方模型库」里下载并启用推荐的 `otoha-20261205h`；
- 或先从 [官方模型卡](/models/catalog) 下载 `.omp` 文件，再展开「手动导入本地 .omp 模型文件」离线导入。

导入激活后立即生效，不需要重启应用或输入法。

## Windows 安装 Otoha 会影响已有的官方小狼毫吗

不会。Windows 版 Otoha 使用 5 组独立的 TSF COM GUID、独立服务 `OtohaWeaselServer.exe`、独立命名管道、独立注册表根键 `Software\Otoha\Weasel` 和独立用户目录 `%APPDATA%\OtohaRime`。安装、升级或卸载都不会触碰官方小狼毫的文件和配置。

## Windows 下载安装包时出现 SmartScreen 拦截

目前个人开源项目没有购置商业 EV 代码签名证书，Windows Defender SmartScreen 对新发布的 `.exe` 通常会弹出未知发布者警告。建议先按 [独立核验 SHA-256 与 GPG 签名](/security/verification) 核对文件哈希与 [下载中心](/download) 公布值一致，确认无误后再点「更多信息 -> 仍要运行」。

## Linux 装完 `otoha` 后在 Fcitx5 里找不到「Otoha（音羽）」

按顺序排查三项：

1. 确认已安装 `fcitx5-otoha`，且系统中的 Fcitx5 版本 >= `5.1`；
2. 重启一次 Fcitx5（例如执行 `fcitx5 -r -d`）让它重新扫描刚安装的插件；
3. 检查后台守护进程与托管服务是否在运行：`otohactl status` 和 `otohactl doctor`（或 `systemctl --user status otoha-worker.service`）。

## 如何回滚到旧模型，或避免自动升级把轻量模型覆盖掉

在 **Otoha Studio -> 模型管理** 中，如果刚发生过自动模型更新，顶部会显示「回滚至上一模型」按钮。只要你手动切换到任意非默认首选模型（比如从旗舰版切到 30 MiB 轻量版），Studio 就会把它标记为手动钉选，后续后台检测不会再自动切回旗舰版；想恢复自动跟随官方首选时取消钉选即可。

## 关闭 Otoha Studio 窗口后还能打字吗

可以。输入法前端直接和后台的 `otoha-runtime` 守护进程通信，后台定时更新也已由操作系统定时器调用 `otohactl update tick` 独立接管。Otoha Studio 默认在关闭窗口时直接退出以释放 WebView 内存，既不会中断打字也不会中断定时更新检测；如习惯常驻托盘，可在「手感与隐私」中按需开启托盘驻留。

## 老旧电脑或低内存设备选哪个模型

建议选轻量版 `otoha-20261129a-pro.omp`（约 `30.18 MiB`）。体积只有旗舰版的一半左右，内存占用更小，单核延迟 `5.30 ms`，第三方 PD 整句准确率 `81.25%`。对比参数见 [官方 `.omp` 模型卡](/models/catalog)。
