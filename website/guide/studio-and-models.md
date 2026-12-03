---
title: Studio 与输入体验
description: 介绍 Otoha 的全拼/双拼方案、模糊音、Tab 原地整句轮换、输入手感配置与 .omp 模型热切换。
---

# Studio 与输入体验

Otoha Studio 是按需启动的跨平台图形控制面板（底层全部委托本机 `otohactl` 执行），用于管理 `.omp` 模型、调整输入方案与手感、查看本地脱敏统计及排查连接问题。所有设置修改后即时生效，不需要重启输入法；默认关闭窗口即退出释放内存，若希望常驻系统托盘，可在「手感与隐私」中按需开启。

## 1. 拼音方案与模糊音

在 **输入方案** 页中，单击卡片即可切换全拼、7 套内置双拼（小鹤、自然码、微软、搜狗、紫光、智能 ABC、拼音加加）或自定义双拼键位。

- 全拼支持不带隔音符的裸连整句、声母简拼与简全混拼（例如 `wshizgr` 可直接切出「我是中国人」），也支持未敲完最后一个音节时的前缀续写。
- 选择任意双拼方案后，下方会显示对应的声韵母键位图；实际打字时，悬浮候选窗第一行会自动把双拼按键展开为 `'` 分隔的全拼音节，方便核对拼写。
- 页面底部的模糊音开关支持独立勾选 11 组常用规则（`z/zh`、`c/ch`、`s/sh`、`l/n`、`f/h`、`r/l`、`an/ang`、`en/eng`、`in/ing`、`ian/iang`、`uan/uang`）。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-schemes.png" alt="Otoha Studio 输入方案页面：小鹤双拼键位图与模糊音开关" />
  <figcaption>「输入方案」页：支持全拼、7 套主流双拼、自定义键位编辑器与 11 组模糊音</figcaption>
</figure>

## 2. `Tab` 原地整句轮换

中文里经常出现整句读音完全相同、只有一两处用字不同的情况（比如「实验 / 试验」「他 / 她」「做了 / 作了」），或者音节边界有多种切法（比如 `xian` 与 `xi'an`）。

为了减少退格重打，Otoha 的默认候选栏（每页 7 个候选）只把第 1 候选留给整句，第 2–7 候选留给前缀词和单字。当模型发现第 1 句和第 2 句分差很接近时，停手约 0.4–0.5 秒后会在第 1 候选末尾亮起一个 `⇥` 轻提示。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/fcitx5-typing-light.png" alt="停手后第 1 候选末尾亮起 ⇥ 提示的真实 Fcitx5 截图" />
  <figcaption>停手防抖后，第 1 候选末尾亮起单字符 ⇥，提示存在同分近邻整句</figcaption>
</figure>

此时按 `Tab`（或 `Shift + Tab` 反向切换），第 1 候选会在原地轮换 Beam-5（多路径切分时最多 6–7 路）整句备选，并在末尾显示 `{k}/{n} · 旧→新` 差异注释，方便立刻看清改动的位置；如果切到了不同音节切分路径，顶部的全拼编码行也会同步更新。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/fcitx5-tab-light.png" alt="按下 Tab 后第 1 候选原地切换为试验并显示 2/5 · 实验→试验 差异注释的真实截图" />
  <figcaption>按一次 Tab 后第 1 候选原地切换为「试验」，末尾附带「2/5 · 实验→试验」差异注释，其余候选位置不变</figcaption>
</figure>

## 3. 输入手感与外观选项

在 **手感与隐私** 页中可以调整日常打字习惯：每页候选数（默认 7 个，可选 3–9）、横排或竖排候选导航、行内预编辑开关（默认关闭，让悬浮框固定在光标旁不随输入跳动）、标点一键顶屏、简繁实时输出，以及整句轮换快捷键（`Tab`、反引号 `` ` `` 或关闭）。

翻页键（`,` / `.` 或 `-` / `=`）、以词定字（`[` / `]`）、轮换提示灵敏度和统计排除应用列表收在底部的「高级手感与隐私选项」折叠区中。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-preferences.png" alt="Otoha Studio 手感与隐私设置页面" />
  <figcaption>「手感与隐私」页：常用输入手感平铺展示，低频微调参数折叠收纳</figcaption>
</figure>

## 4. `.omp` 模型获取、热切换与回滚

在 **模型管理** 页的「官方模型库」中可直接查看旗舰 DPO、退火稳健与 30 MiB 轻量版三个轨道的模型，点击「下载并启用」后会自动完成 SHA-256 校验与纯 Rust 流式解包并激活。离线机器可以展开「手动导入本地 .omp 模型文件」选择本机文件导入。

点击已安装模型的「切换启用」会立刻替换内存中的模型，用户词和个人设置保持不变。如果开启了自动模型更新且新版手感不合预期，页面顶部会出现一键回滚按钮；手动切回旧模型后，Studio 会自动钉选该版本，避免后台检测再次把你切回默认首选。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-models.png" alt="Otoha Studio 模型管理页：官方模型库与一键下载切换" />
  <figcaption>「模型管理」页：支持在线拉取、本地导入、热切换与折叠的高级解码参数</figcaption>
</figure>

习惯终端或无图形界面操作的用户可以直接调用 `otohactl` 命令：

```bash
# 校验 .omp 模型包完整性与清单格式（不导入）
otohactl model check path/to/otoha-20261202y.omp

# 导入并切换模型
otohactl model import path/to/otoha-20261202y.omp
otohactl model switch otoha-20261202y

# 或直接按签名目录在线下载并激活（需先通过 otohactl update consent --allow-check 同意联网）
otohactl model install otoha-20261202y

# 查看当前运行时状态、服务托管状态与诊断报告
otohactl status
otohactl doctor
```
