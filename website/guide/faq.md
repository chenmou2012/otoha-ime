---
title: 常见问题与排障
description: 安装后无模型待机、与小狼毫共存、SmartScreen 提示、Fcitx5 插件检测与模型回滚等常见问题解答。
---

# 常见问题与排障

## 安装完成后打字没有中文候选

从 `0.4.0` 开始，Windows 安装包不再内置 60 MiB 模型文件，避免每次程序小更新都要重复下载大体积权重。安装完成后，打开 **Otoha Studio -> 模型管理**：

- 在「官方模型库」里下载并启用推荐的 `otoha-20261202y`；
- 或先从 [官方模型卡](/models/catalog) 下载 `.omp` 文件，再展开「手动导入本地 .omp 模型文件」离线导入。

导入激活后立即生效，不需要重启应用或输入法。

## Windows 安装 Otoha 会影响已有的官方小狼毫吗

不会。Windows 版 Otoha 使用 5 组独立的 TSF COM GUID、独立服务 `OtohaWeaselServer.exe`、独立命名管道、独立注册表根键 `Software\Otoha\Weasel` 和独立用户目录 `%APPDATA%\OtohaRime`。安装、升级或卸载都不会触碰官方小狼毫的文件和配置。

## Windows 下载安装包时出现 SmartScreen 拦截

目前个人开源项目没有购置商业 EV 代码签名证书，Windows Defender SmartScreen 对新发布的 `.exe` 通常会弹出未知发布者警告。建议先按 [独立核验 SHA-256 与 GPG 签名](/security/verification) 核对文件哈希与 [下载中心](/download) 公布值一致，确认无误后再点「更多信息 -> 仍要运行」。

## macOS 打开安装包提示「已损坏」或在输入法列表找不到「Otoha 音羽输入法」

1. **Gatekeeper 隔离提示**：开源预编译包采用本地 ad-hoc 签名，通过浏览器下载的 `.pkg` / `.tar.gz` 会被 macOS 打上 `com.apple.quarantine` 隔离属性。推荐使用 [macOS 安装指南](/guide/install-macos) 中的终端一键安装脚本，或在打开前执行 `xattr -d com.apple.quarantine ~/Downloads/Otoha-*-macos-arm64.pkg`。
2. **输入法列表未刷新**：若安装后在「系统设置 -> 键盘 -> 输入法 -> 编辑…」中尚未看到「Otoha 音羽输入法」，请注销并重新登录当前 macOS 用户会话。

## Linux 装完 `otoha` 后在 Fcitx5 里找不到「Otoha（音羽）」

按顺序排查三项：

1. 确认已安装 `fcitx5-otoha`，且系统中的 Fcitx5 版本 >= `5.1`；
2. 重启一次 Fcitx5（例如执行 `fcitx5 -r -d`）让它重新扫描刚安装的插件；
3. 检查后台守护进程是否在运行：`systemctl --user status otoha-worker.service` 和 `otoha-runtime status`。

## 如何回滚到旧模型，或避免自动升级把轻量模型覆盖掉

在 **Otoha Studio -> 模型管理** 中，如果刚发生过自动模型更新，顶部会显示「回滚至上一模型」按钮。只要你手动切换到任意非默认首选模型（比如从旗舰版切到 30 MiB 轻量版），Studio 就会把它标记为手动钉选，后续后台检测不会再自动切回旗舰版；想恢复自动跟随官方首选时取消钉选即可。

## 关闭 Otoha Studio 窗口后还能打字吗

可以。输入法前端直接和后台的 `otoha-runtime` 守护进程通信，关闭 Studio 窗口或彻底退出 Studio 都不会中断打字。

## 老旧电脑或低内存设备选哪个模型

建议选轻量版 `otoha-20261129a-pro.omp`（约 `30.18 MiB`）。体积只有旗舰版的一半左右，内存占用更小，单核延迟 `5.30 ms`，第三方 PD 整句准确率 `81.25%`。对比参数见 [官方 `.omp` 模型卡](/models/catalog)。
