<script setup lang="ts">
/**
 * 评测基准展示组件（用于 /models/benchmarks 完整页与首页紧凑模式）。
 * 基于原生 SVG 交互式 ParetoChart 与 OtohaBench v1.5 完整明细表。
 * 许可证：GPL-3.0-or-later
 */

import { computed } from "vue";
import { benchmarks } from "../../../data/benchmarks";
import ParetoChart from "./ParetoChart.vue";

withDefaults(
  defineProps<{
    compact?: boolean;
  }>(),
  {
    compact: false,
  },
);

const sortedSystems = computed(() =>
  [...benchmarks.systems].sort((a, b) => b.compositeP1 - a.compositeP1),
);
</script>

<template>
  <div class="bench-block">
    <ParetoChart />

    <div v-if="!compact" class="bench-table-wrap">
      <table class="bench-table">
        <thead>
          <tr>
            <th>评测系统</th>
            <th>上下文</th>
            <th>综合 P@1</th>
            <th>真实前文</th>
            <th>上下文消歧</th>
            <th>纯单句</th>
            <th>尾键 P50</th>
            <th>峰值内存</th>
            <th>包体积</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="s in sortedSystems"
            :key="s.id"
            :class="{ 'is-v2-row': s.family === 'otoha_v2_1t' || s.family === 'otoha_v2_4t' }"
          >
            <td>
              <span class="bench-model-name">{{ s.label }}</span>
              <span
                v-if="s.family === 'otoha_v2_1t' || s.family === 'otoha_v2_4t'"
                class="bench-preferred-pill"
              >
                V2 原生
              </span>
            </td>
            <td class="otoha-num">{{ s.contextCapable ? "支持" : "无" }}</td>
            <td class="otoha-num is-highlight">{{ s.compositeP1.toFixed(2) }}%</td>
            <td class="otoha-num">{{ s.realCtxP1.toFixed(2) }}%</td>
            <td class="otoha-num">{{ s.ctxDisambigP1.toFixed(2) }}%</td>
            <td class="otoha-num">{{ s.singleCoreP1.toFixed(2) }}%</td>
            <td class="otoha-num">{{ s.latP50Ms.toFixed(2) }} ms</td>
            <td class="otoha-num">{{ s.peakRssMib.toFixed(0) }} MiB</td>
            <td class="otoha-num">{{ s.packageMib.toFixed(1) }} MiB</td>
          </tr>
        </tbody>
      </table>
    </div>

    <p class="bench-footnote">
      {{ benchmarks.protocol }}
    </p>
  </div>
</template>

<style scoped>
.bench-block {
  display: flex;
  flex-direction: column;
  gap: 18px;
}

.bench-table-wrap {
  overflow-x: auto;
  border: 1px solid var(--otoha-border-strong);
  border-radius: 10px;
  background-color: var(--otoha-surface);
}

.bench-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 13px;
  margin: 0 !important;
}

.bench-table th,
.bench-table td {
  padding: 10px 12px;
  border-bottom: 1px solid var(--otoha-border);
  white-space: nowrap;
}

.bench-table tbody tr:last-child td {
  border-bottom: none;
}

.bench-table tbody tr.is-v2-row {
  background-color: var(--otoha-accent-soft);
}

.bench-model-name {
  font-weight: 600;
  color: var(--vp-c-text-1);
}

.bench-preferred-pill {
  display: inline-block;
  margin-left: 7px;
  padding: 1px 6px;
  border-radius: 4px;
  font-size: 11px;
  font-weight: 650;
  color: var(--otoha-accent);
  border: 1px solid var(--otoha-accent-border);
  background-color: var(--otoha-surface);
}

.is-highlight {
  color: var(--otoha-accent);
  font-weight: 700;
}

.bench-footnote {
  margin: 0 !important;
  font-size: 12.5px;
  line-height: 1.65;
  color: var(--vp-c-text-3);
  max-width: none !important;
}
</style>
