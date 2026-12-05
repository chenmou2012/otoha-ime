<script setup lang="ts">
/**
 * 评测基准展示与双图切换组件（用于首页紧凑展示与 /models/benchmarks 完整页）。
 * 许可证：GPL-3.0-or-later
 */

import { ArrowUpRight } from "lucide-vue-next";
import { ref } from "vue";
import { formatMiB, releases } from "../../../data/releases";

withDefaults(
  defineProps<{
    compact?: boolean;
  }>(),
  {
    compact: false,
  },
);

const activeChart = ref<"challenge" | "overview">("challenge");
</script>

<template>
  <div class="bench-block">
    <div class="bench-toolbar">
      <div class="bench-tabs" role="tablist" aria-label="评测图表切换">
        <button
          type="button"
          role="tab"
          :aria-selected="activeChart === 'challenge'"
          class="bench-tab"
          :class="{ 'is-active': activeChart === 'challenge' }"
          @click="activeChart = 'challenge'"
        >
          OtohaBench v1 Challenge（高难同音对抗）
        </button>
        <button
          type="button"
          role="tab"
          :aria-selected="activeChart === 'overview'"
          class="bench-tab"
          :class="{ 'is-active': activeChart === 'overview' }"
          @click="activeChart = 'overview'"
        >
          四基准生态总览（PD / TP / Natural / Challenge）
        </button>
      </div>

      <a
        v-if="compact"
        href="/models/benchmarks"
        class="bench-more-link"
      >
        <span>查看完整评测与口径</span>
        <ArrowUpRight :size="15" :stroke-width="1.8" />
      </a>
    </div>

    <div class="bench-figure-frame">
      <img
        v-show="activeChart === 'challenge'"
        src="/assets/e01_ecosystem_ob_chal_p1_zh.png"
        alt="OtohaBench v1 Challenge 高难对抗句准确率与单核延迟对比图"
      />
      <img
        v-show="activeChart === 'overview'"
        src="/assets/e01_ecosystem_overview_4bench_zh.png"
        alt="OpenIME PD / TP 与 OtohaBench Natural / Challenge 四基准总览图"
      />
    </div>

    <div v-if="!compact" class="bench-table-wrap">
      <table class="bench-table">
        <thead>
          <tr>
            <th>官方模型包</th>
            <th>轨道</th>
            <th>打包体积</th>
            <th>OpenIME PD</th>
            <th>OpenIME TP</th>
            <th>OtohaBench Natural</th>
            <th>OtohaBench Challenge</th>
            <th>单核 P50 延迟</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="m in releases.models" :key="m.model_id">
            <td>
              <span class="bench-model-name">{{ m.display_name }}</span>
              <span v-if="m.preferred" class="bench-preferred-pill">默认首选</span>
            </td>
            <td>{{ m.track === "flagship" ? "旗舰双端记忆表" : "轻量经典" }}</td>
            <td class="otoha-num">{{ formatMiB(m.size_bytes) }}</td>
            <td class="otoha-num">{{ m.metrics.pd_p1.toFixed(2) }}%</td>
            <td class="otoha-num">{{ m.metrics.tp_p1.toFixed(2) }}%</td>
            <td class="otoha-num">{{ m.metrics.ob_natural_p1.toFixed(2) }}%</td>
            <td class="otoha-num is-highlight">{{ m.metrics.ob_challenge_p1.toFixed(2) }}%</td>
            <td class="otoha-num">{{ m.metrics.p50_ms.toFixed(2) }} ms</td>
          </tr>
        </tbody>
      </table>
    </div>

    <p class="bench-footnote">
      评测口径：零上下文全拼整句冷启动、关闭个人学习与模糊音、AMD Ryzen 7 H 255 单核单线程（<code>taskset -c 0</code>）。
      图中主力曲线为旗舰版 <code>otoha-20261205h</code>（默认推荐 Beam-3，音节序列实测 PD <strong class="otoha-num">84.0%</strong> /
      Natural <strong class="otoha-num">87.0%</strong> / Challenge <strong class="otoha-num">84.5%</strong>）；
      不带隔音符的裸连全拼端到端 <code>compose</code> 实测为第三方 OpenIME PD
      <strong class="otoha-num">80.3%</strong>（<span class="otoha-num">8.4 ms</span>）、OtohaBench Natural
      <strong class="otoha-num">84.7%</strong>、Challenge <strong class="otoha-num">81.5%</strong>（真实逐键总 P50
      <span class="otoha-num">4.83 ms</span>）。
    </p>
  </div>
</template>

<style scoped>
.bench-block {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.bench-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.bench-tabs {
  display: inline-flex;
  padding: 3px;
  border-radius: 8px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  gap: 4px;
  flex-wrap: wrap;
}

.bench-tab {
  padding: 6px 12px;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  transition:
    background-color 180ms var(--otoha-ease),
    color 180ms var(--otoha-ease),
    border-color 180ms var(--otoha-ease);
}

.bench-tab:hover {
  color: var(--vp-c-text-1);
}

.bench-tab.is-active {
  background-color: var(--otoha-surface);
  border-color: var(--otoha-border-strong);
  color: var(--otoha-accent);
  font-weight: 600;
}

.bench-more-link {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 13.5px;
  font-weight: 600;
  color: var(--otoha-accent);
  text-decoration: none;
}

.bench-more-link:hover {
  color: var(--otoha-accent-hover);
  text-decoration: underline;
  text-underline-offset: 4px;
}

.bench-figure-frame {
  border: 1px solid var(--otoha-border);
  border-radius: 10px;
  background-color: #ffffff;
  padding: 12px;
  overflow: hidden;
}

.bench-figure-frame img {
  display: block;
  width: 100%;
  height: auto;
  border-radius: 4px;
}

.bench-table-wrap {
  overflow-x: auto;
  border: 1px solid var(--otoha-border);
  border-radius: 10px;
  background-color: var(--otoha-surface);
}

.bench-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 13.5px;
  margin: 0 !important;
}

.bench-table th,
.bench-table td {
  padding: 11px 14px;
  border-bottom: 1px solid var(--otoha-border);
  white-space: nowrap;
}

.bench-table tbody tr:last-child td {
  border-bottom: none;
}

.bench-model-name {
  font-weight: 600;
  color: var(--vp-c-text-1);
}

.bench-preferred-pill {
  display: inline-block;
  margin-left: 8px;
  padding: 1px 7px;
  border-radius: 4px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--otoha-signal);
  background-color: var(--otoha-signal-soft);
}

.is-highlight {
  color: var(--otoha-accent);
  font-weight: 700;
}

.bench-footnote {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.65;
  color: var(--vp-c-text-3);
}
</style>
