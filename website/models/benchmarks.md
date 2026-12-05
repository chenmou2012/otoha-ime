---
title: 单核实测与四基准评测
description: Otoha 在 OpenIME PD/TP 与 OtohaBench Natural/Challenge 四个评测集上的单核延迟与整句准确率实测。
---

# 单核实测与四基准评测

所有对比数据都在同一台机器上绑定单核单线程跑出，关闭云端联想、个人词频学习与模糊音。

<BenchmarkComparison />

## 四个基准的考察侧重

| 基准集 | 来源 | 主要测试内容 |
| :--- | :--- | :--- |
| OpenIME PD | 第三方开源公开基准（书面语与新闻） | 标准全拼书面语长句准确率 |
| OpenIME TP | 第三方开源公开基准（口语与短句） | 日常口语、短语和跨语体泛化 |
| OtohaBench Natural | 自建自然场景分层评测集 | 日常聊天、科技与编程、百科、影视娱乐与长句（含 33–64 字长句） |
| OtohaBench Challenge | 自建高难同音对抗评测集 | 同音最小对、音节切分歧义（如 `xian` / `xi'an`）、多音字与长距离消歧 |

## 评测口径与外部对照说明

- 测试硬件为 AMD Ryzen 7 H 255，全程使用 `taskset -c 0` 限制在单核单线程，全拼整句零上下文冷启动。
- 曲线图与上表统计的是标准音节序列输入下的整句首候选准确率（`P@1`，旗舰版 `otoha-20261205h` 默认推荐 Beam-3，历史基线为 Beam-5）。在真实键盘不带隔音符的裸连全拼端到端 `compose` 链路（切分器 + 神经解码 + 词库融合）下，旗舰版 `otoha-20261205h` 的实测结果为：OpenIME PD `80.3%`（`8.4 ms`）、OtohaBench Natural `84.7%`、OtohaBench Challenge `81.5%`，5,054 次真实逐键总 P50 延迟 `4.83 ms`。
- 图中的外部开源方案均采用各自现行桌面默认或推荐配置，包括水杉 MSIME `rerank-v2` ONNX（`6x256` / `8x448`）、青简词图搭配含章·通变重排或知意 1.4V2-L12、Rime 白霜 + 万象 LTS，以及 Lime `dict-llm-v1`（`n=400` 抽样）。
