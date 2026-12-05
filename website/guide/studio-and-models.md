---
title: Studio 与日常输入体验
description: 指导你在 Otoha Studio 与终端中配置输入方案、模糊音、Tab 整句轮换、离线工具箱与 .omp / .olp / .orp 扩展包。
---

# Studio 与日常输入体验

Otoha Studio 是按需启动的图形控制面板，全部操作通过本机 `otohactl` 执行。所有修改即时生效，不需要重启输入法；默认关闭窗口即退出释放内存（如需常驻托盘，可在「手感与隐私」中开启）。

## 1. 上下文消歧与离线工具箱

- **本地前文感知**：输入法在起句首键自动读取光标左侧前文（支持宿主 `SurroundingText` 与本地会话缓冲双源仲裁），同一串拼音会自动随语境切换整句候选。例如输入 `kan'yi'xia'ying'xiang`，在医学检查语境下优先给出「看一下影像」，在政策讨论语境下优先给出「看一下影响」。
- **隐私模式隔离**：开启严格隐私模式（ZDR）后，会话缓存立即清零且不再读写习惯库与统计库。详见 [物理断网、隐私模式与诊断采集](/security/privacy-architecture)。
- **离线工具箱（`ORP v1.0`）**：零网络环境下支持本地计算与快捷展开：
  - 数学求值：输入 `=sqrt(2)*100`、`=(128+64)*3` 直接输出计算结果；
  - 日期与金额：输入 `date`、`time`、`rmb12345` 展开 ISO 日期、中文日期与规范人民币大写；
  - 成对排版符号：支持 `Shift+[` 等快捷输出直角引号（`「」` / `『』`）。

## 2. 切换拼音方案与模糊音

在 **输入方案** 页中，单击卡片即可切换全拼、7 套内置双拼（小鹤、自然码、微软、搜狗、紫光、智能 ABC、拼音加加）或自定义双拼键位。

- 全拼支持裸连整句、声母简拼与简全混拼（例如 `wshizgr` 切出「我是中国人」），也支持未敲完末音节的前缀续写。
- 使用双拼时，候选窗首行自动把按键展开为 `'` 分隔的全拼音节，方便核对。
- 页面底部支持按需勾选 11 组软模糊音（`z/zh`、`c/ch`、`s/sh`、`l/n`、`f/h`、`r/l`、`an/ang`、`en/eng`、`in/ing`、`ian/iang`、`uan/uang`）。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-schemes.png" alt="Otoha Studio 输入方案页面：小鹤双拼键位图与模糊音开关" />
  <figcaption>「输入方案」页：全拼、7 套主流双拼、自定义键位编辑器与 11 组软模糊音</figcaption>
</figure>

## 3. 用 `Tab` 原地轮换同音整句

当整句读音完全相同、仅个别用字不同（例如「实验 / 试验」「他 / 她」「做了 / 作了」），或存在多种音节切分（例如 `xian` / `xi'an`）时，不需要退格重打。

默认候选栏（每页 7 项）把第 1 项留给整句，第 2–7 项留给前缀词和单字。如果模型发现第 1 句和第 2 句分差接近，停手约 0.4–0.5 秒后会在第 1 候选末尾显示 `⇥` 轻提示：

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/fcitx5-typing-light.png" alt="停手后第 1 候选末尾亮起 ⇥ 提示的真实 Fcitx5 截图" />
  <figcaption>停手防抖后，第 1 候选末尾亮起单字符 ⇥，提示存在同分近邻整句</figcaption>
</figure>

按 `Tab`（或 `Shift + Tab` 反向切换），第 1 候选原地切换为备选整句并在末尾标注 `{k}/{n} · 旧→新` 差异，其余候选位置不变；若切换到不同切分路径，顶部全拼编码行同步更新。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/fcitx5-tab-light.png" alt="按下 Tab 后第 1 候选原地切换为试验并显示 2/5 · 实验→试验 差异注释的真实截图" />
  <figcaption>按下 Tab 后第 1 候选原地切换为「试验」，末尾标注差异位置</figcaption>
</figure>

## 4. 调整输入手感与外观

在 **手感与隐私** 页中可以调整每页候选数（默认 7，可选 3–9）、横排/竖排导航、行内预编辑开关（默认关闭，使悬浮框固定在光标旁不跳动）、标点顶屏、简繁输出及整句轮换热键（`Tab`、反引号 `` ` `` 或关闭）。翻页键、以词定字（`[` / `]`）、轮换提示灵敏度与统计排除应用收在底部折叠区中。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-preferences.png" alt="Otoha Studio 手感与隐私设置页面" />
  <figcaption>「手感与隐私」页：高频选项平铺展示，低频微调折叠收纳</figcaption>
</figure>

## 5. 热切换 `.omp` 模型、`.olp` 词库与 `.orp` 规则包

在 **模型管理** 页中可以下载官方模型、导入本地 `.omp` 归档，或挂载独立 [OLP v1](/spec/olp-v1) 词库与 [ORP v1](/spec/orp-v1) 规则包。激活新模型会立刻替换内存权重，个人短语与配置保持不变；若新版手感不合预期，可一键回滚并钉选版本。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-models.png" alt="Otoha Studio 模型管理页：官方模型库与一键下载切换" />
  <figcaption>「模型管理」页：在线拉取、本地导入、热切换与回滚</figcaption>
</figure>

习惯命令行的用户可直接通过 `otohactl` 操作（完整命令见 [otohactl 命令行参考](/spec/cli-reference)）：

```bash
# 校验 .omp 模型包完整性与清单格式（不导入）
otoha-runtime check path/to/model.omp

# 导入并立即切换模型
otohactl model import path/to/model.omp --switch

# 导入并启用独立词库包 / 规则包
otohactl lexicon import path/to/domain.olp
otohactl rule import path/to/toolbox.orp

# 查看状态与一站式体检
otohactl status
otohactl doctor
```
